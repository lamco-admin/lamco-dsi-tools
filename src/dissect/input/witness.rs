//! The input witness: A window that records the keyboard and pointer events
//! the compositor delivers to it.
//!
//! This is the watching half of the closed loop. `dsido` injects input and
//! records when it sent each step; the witness is an ordinary client with an
//! ordinary window, and records each `wl_keyboard` and `wl_pointer` event as
//! it arrives, with the time the event carries (the compositor's, in
//! milliseconds with no fixed start) and the instrument's arrival time. Both
//! instruments read the same clock when they run on one machine since one
//! boot, which is what lets `dsitell loop` take the time from a step being
//! sent to its event arriving.
//!
//! The witness also reacts, as a client would: After an event it attaches a
//! buffer of the other of two colors and commits, and records the commit,
//! the frame callback and, where the compositor offers `wp_presentation`,
//! the feedback that says when that frame was shown. The time in the
//! feedback is on the clock the compositor names, and is kept as that.
//!
//! It injects nothing and changes nothing but its own window. Events reach
//! it only while its window has the focus, for keys, or is under the
//! pointer. Whether the window was ever in a state to receive anything is
//! therefore recorded too: Each configure with the states the compositor gave
//! the window (activated among them), the outputs its surface entered and
//! left, and the keyboard focus coming and going. A window that a dialog
//! covered for the whole run has none of these, and the summary says so.
//!
//! What a seat has changes while a window is open. A seat has the touch
//! capability for as long as there is a touch device, and a device
//! `dsido kernel inject` makes is there for one command: The capability comes
//! with the tap's device, goes with it, and comes again with the drag's. So
//! the witness asks for a seat's keyboard, pointer and touch each time the
//! seat says it has one, and gives the object back when the seat says it
//! has none. That is what the protocol's text for `wl_seat.capabilities`
//! asks of a client (`wayland.xml` of wayland-client 0.31.15): When a
//! capability is removed the client should release the object, on which no
//! further events come, and an object of version 5 or later "must not send
//! events if created before the most recent event notifying the client of
//! an added" capability. Until 2026-11-28 the witness asked once and kept
//! what it got. On Sway 1.9 a tap was then seen and the drag after it was
//! not: The object of the first device's time was all the witness held when
//! the second device came. Each `seat_capabilities` record says what the
//! seat gained and lost, and each `seat_device` record what the witness
//! asked for or gave back, and when.
//!
//! With `--markers` the frame the witness commits in answer to an event
//! carries a screen marker (`crate::screen_marker`) in place of the other
//! color: A block of cells that encodes the commit's number. A capture taken
//! with pixel reading on then finds that number in the buffer that shows the
//! frame, which is what ties an input event to the pixels that changed for
//! it. The watcher still alters nothing but its own window, and still only
//! in answer to an event that was delivered to it: What it paints changes,
//! not when or whether it paints.
//!
//! # The animation, which is `dsido`'s
//!
//! The same window, presenting on its own initiative, is a source of screen
//! change: A frame with the next counter at a requested rate, each commit
//! with its deadline, its frame callback and its presentation feedback. That
//! is [`animator`], and it is a driver, run by `dsido screen animate` and
//! never by `dsisee`. The line between the two is the one the toolkit draws
//! everywhere: The witness paints when the desktop delivers it an event, as
//! any client's window does, and what the screen then shows is the desktop's
//! doing. The animation makes the screen change sixty times a second for as
//! long as it runs, with nothing asking it to, so that capture routes that
//! send a frame only when the screen changes have frames to send. It changes
//! what a compositor composes, what a capture route delivers and what every
//! probe beside it measures, which is a change to the machine by purpose and
//! not by side effect. It lives in this file, beside the watcher, because the
//! two are one client, as the clipboard's and the outputs' drivers live
//! beside the watchers of their protocols.

use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::{self, WlSurface};
use wayland_client::protocol::wl_touch::{self, WlTouch};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::presentation_time::client::wp_presentation::{self, WpPresentation};
use wayland_protocols::wp::presentation_time::client::wp_presentation_feedback::{
    self, WpPresentationFeedback,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
    self, XdgActivationTokenV1,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use wayland_protocols::xdg::shell::client::xdg_surface::{self, XdgSurface};
use wayland_protocols::xdg::shell::client::xdg_toplevel::{self, XdgToplevel};
use wayland_protocols::xdg::shell::client::xdg_wm_base::{self, XdgWmBase};

use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::closed_loop;
use crate::record::{Initiative, Kind, Native, Record, ResKind};
use crate::screen_marker::{self, Emitter};
use crate::soak::SoakArgs;
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::{Fault, wayland};

const MECHANISM: (&str, &str) = ("input-witness", "input.witness");

/// The animation's mechanism. It is a driver's, and `dsido` runs it.
const ANIMATION: (&str, &str) = ("animate-screen", "capture.animate_screen");

/// Which of the two commands a window belongs to: The mechanism its records
/// go out under, and the names the compositor is given for it.
#[derive(Debug, Clone, Copy)]
struct Identity {
    mechanism: (&'static str, &'static str),
    title: &'static str,
    app_id: &'static str,
}

const WITNESS_WINDOW: Identity = Identity {
    mechanism: MECHANISM,
    title: "dsisee input witness",
    app_id: "dsisee-input-witness",
};

/// The app id of the animation's window, which a capture of a window takes
/// when it names none.
pub(crate) const ANIMATION_APP_ID: &str = "dsido-screen-animate";

const ANIMATION_WINDOW: Identity = Identity {
    mechanism: ANIMATION,
    title: "dsido screen animate",
    app_id: ANIMATION_APP_ID,
};

/// The window's size when the compositor leaves it to the client.
const DEFAULT_SIZE: (u32, u32) = (640, 360);

/// The two colors the window alternates between, as XRGB.
const COLORS: [u32; 2] = [0x0020_2830, 0x0030_6090];

/// `CLOCK_MONOTONIC`, as `wp_presentation.clock_id` names it.
const CLOCK_MONOTONIC: u32 = 1;

#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct WitnessArgs {
    /// How long the window stays open and records, in seconds
    #[arg(short, long, default_value = "20")]
    pub duration: u64,

    /// Ask the compositor to make the window fill an output
    #[arg(long)]
    pub fullscreen: bool,

    /// Stop after this many input events (default: 5000, and no limit with --soak)
    #[arg(long)]
    pub max_events: Option<usize>,

    /// Answer each input event with a frame that carries a screen marker, for `dsitell glass`
    #[arg(long)]
    pub markers: bool,

    /// Make the window fill this output, by the name `wl_output` gives it
    #[arg(short, long, value_name = "NAME")]
    pub output: Option<String>,

    /// Wait this long at most (as 30s) for the window to be given the keyboard focus before --duration starts to count, and record when it came
    #[arg(long, value_name = "DURATION", value_parser = timing::parse_span)]
    pub wait_focus: Option<Duration>,

    #[command(flatten)]
    pub soak: SoakArgs,
}

/// The number of input events a witness stops at when its line names none
/// and it is not a long run.
const DEFAULT_MAX_EVENTS: usize = 5000;

/// What the witness is asked to do.
#[derive(Debug, Clone)]
struct Plan {
    duration: Duration,
    /// The output the window is to fill, when one was named.
    output: Option<String>,
    fullscreen: bool,
    max_events: usize,
    markers: bool,
    /// How long to wait for the keyboard focus before the duration counts.
    wait_focus: Option<Duration>,
}

/// What changes in the animation's window from one frame to the next, beside
/// the marker. It decides how much of the surface each commit damages, which
/// is what a capture route that follows damage is given to do.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Pattern {
    /// Only the marker changes, so a commit damages 216 by 216 pixels
    #[default]
    Marker,
    /// The whole window changes between two dark shades, so a commit damages all of it
    Flash,
}

impl Pattern {
    fn label(self) -> &'static str {
        match self {
            Self::Marker => "marker",
            Self::Flash => "flash",
        }
    }
}

/// What an animation is asked to do.
#[derive(Debug, Clone)]
pub(crate) struct AnimationPlan {
    pub duration: Duration,
    /// The output the window is to fill, when one was named.
    pub output: Option<String>,
    /// Frames to commit in a second.
    pub rate: u32,
    pub pattern: Pattern,
    pub fullscreen: bool,
}

/// What the window's frames show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// The other of two colors with each commit.
    Colors,
    /// A screen marker whose counter is the commit's number.
    Markers { emitter: Emitter, pattern: Pattern },
}

/// A buffer of the window, with the file behind it. The instrument writes a
/// frame through the file and the compositor reads it through the pool, so no
/// memory is mapped here.
struct Canvas {
    buffer: WlBuffer,
    backing: File,
    /// The compositor has it and has not said it is done with it.
    busy: bool,
}

/// The buffers a window that shows markers draws into by turns. A buffer the
/// compositor still holds is not written to, and with three there is one
/// free while one is shown and one is on its way.
const MARKED_CANVASES: usize = 3;

/// A frame the window committed.
struct Shown {
    commit: u64,
    /// The counter of the marker it carries.
    marker: Option<u16>,
    requested_ns: u64,
}

struct Witness {
    /// The mechanism every record of this window goes out under.
    mechanism: (&'static str, &'static str),
    shows: Shows,
    records: Vec<Record>,
    surface: WlSurface,
    shm: WlShm,
    presentation: Option<WpPresentation>,
    /// The clock the compositor named for presentation times.
    clock: Arc<PresentationClock>,
    /// The size the compositor last asked for, or the default.
    size: (u32, u32),
    /// The buffers of the current size. Nothing until the first is needed,
    /// and after a configure with another size.
    canvases: Option<Vec<Canvas>>,
    /// Counts the sets of buffers made, so that a release of a buffer of a
    /// size the window no longer has is told from one of a buffer in use.
    generation: u32,
    /// The buffer the last commit attached.
    shown: usize,
    /// The size at which the window was last recorded as too small for a
    /// marker, so that it is said once for each size.
    too_small_at: Option<(u32, u32)>,
    configured: bool,
    /// The states of the last `xdg_toplevel.configure`, which the
    /// `xdg_surface.configure` that follows it makes current.
    pending_states: Vec<u32>,
    /// The serial of the `wl_keyboard.enter` that gave the window the
    /// keyboard focus it has now. Nothing while it has none.
    focus_serial: Option<u32>,
    /// The note of the window's focus under the runtime directory, which an
    /// injector told to wait for a witness reads.
    focus_note: FocusNote,
    /// `xdg_activation_v1`, where the compositor has it, and the token that
    /// was asked for and has not come yet.
    activation: Option<XdgActivationV1>,
    closed: bool,
    /// Input events recorded so far, which is also the next event's number.
    events: usize,
    max_events: usize,
    commits: u64,
    /// Commits the compositor has said the fate of, presented or discarded.
    feedback_told: u64,
    /// A commit whose frame callback has not come yet.
    awaiting_frame: bool,
    /// The event that asked for a redraw while one was in flight.
    redraw_after: Option<u64>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    /// The seat's touch device, for as long as the seat has the capability.
    touch: Option<WlTouch>,
    /// What the seat last said it has, as the bits of `wl_seat.capability`.
    /// Nothing until it has said.
    seat_capabilities: Option<u32>,
    /// The outputs the instrument bound, each with the registry's name for
    /// its global.
    outputs: Vec<(u32, WlOutput)>,
    /// The name each bound output gave, by its global.
    output_names: Vec<(u32, String)>,
    /// The seat, for as long as the window takes input.
    _seat: Option<WlSeat>,
}

/// The time a `wl_keyboard` or `wl_pointer` event carries: Milliseconds on
/// the compositor's clock, with nothing saying where it starts counting.
fn event_time(time_ms: u32) -> Stamp {
    Stamp {
        clock: ClockSource::CompositorMonotonic,
        value_ns: u64::from(time_ms) * 1_000_000,
        role: "time".to_owned(),
    }
}

fn pressed_or_released(raw: u32) -> Native {
    match raw {
        0 => Native::Str("released".to_owned()),
        1 => Native::Str("pressed".to_owned()),
        other => Native::U32(other),
    }
}

fn axis_name(raw: u32) -> Native {
    match raw {
        0 => Native::Str("vertical".to_owned()),
        1 => Native::Str("horizontal".to_owned()),
        other => Native::U32(other),
    }
}

/// An input event's record. `time_ms` is the event's own time, for the events
/// that carry one. `number` is the event's place among the input events the
/// witness recorded.
fn input_record(
    member: &str,
    number: u64,
    mut fields: Vec<(String, Native)>,
    time_ms: Option<u32>,
    arrival_ns: u64,
) -> Record {
    fields.insert(0, ("event".to_owned(), Native::U64(number)));
    if let Some(time_ms) = time_ms {
        fields.push(("time_ms".to_owned(), Native::U32(time_ms)));
    }
    let mut record = Record::observed_at(
        MECHANISM,
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    if let Some(time_ms) = time_ms {
        record.stamps.insert(0, event_time(time_ms));
    }
    record
}

/// Something that is not input: The window's own life and the seat.
fn state_record(member: &str, fields: Vec<(String, Native)>, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    )
}

/// One of the three devices a seat hands out, by its bit in
/// `wl_seat.capability`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeatDevice {
    Pointer,
    Keyboard,
    Touch,
}

impl SeatDevice {
    const ALL: [Self; 3] = [Self::Pointer, Self::Keyboard, Self::Touch];

    fn bit(self) -> u32 {
        match self {
            Self::Pointer => 1,
            Self::Keyboard => 2,
            Self::Touch => 4,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Keyboard => "keyboard",
            Self::Touch => "touch",
        }
    }
}

/// What the witness does about a device when the seat has said what it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeviceChange {
    /// The seat has it and the witness holds no object for it: Ask for one.
    Bind,
    /// The seat no longer has it and the witness holds an object from when
    /// it did: Give that back. A compositor delivers nothing more to it, and
    /// a capability that comes again needs an object asked for anew.
    Release,
}

fn device_change(capabilities: u32, device: SeatDevice, held: bool) -> Option<DeviceChange> {
    match (capabilities & device.bit() != 0, held) {
        (true, false) => Some(DeviceChange::Bind),
        (false, true) => Some(DeviceChange::Release),
        _ => None,
    }
}

fn devices_in(bits: u32) -> Native {
    Native::List(
        SeatDevice::ALL
            .into_iter()
            .filter(|device| bits & device.bit() != 0)
            .map(|device| Native::Str(device.name().to_owned()))
            .collect(),
    )
}

/// What a seat said it has, with what that is more and less than it said
/// before. The first time, everything it has is gained.
fn seat_capabilities_record(raw: u32, before: Option<u32>, arrival_ns: u64) -> Record {
    let before = before.unwrap_or(0);
    state_record(
        "seat_capabilities",
        vec![
            (
                "capabilities".to_owned(),
                Native::bitmask(raw, &[(1, "pointer"), (2, "keyboard"), (4, "touch")]),
            ),
            ("gained".to_owned(), devices_in(raw & !before)),
            ("lost".to_owned(), devices_in(before & !raw)),
        ],
        arrival_ns,
    )
}

/// The witness asking a seat for a device, or giving one back. `arrival_ns`
/// is when the seat said what made it do so, and `requested_ns` when the
/// request was made.
fn seat_device_record(
    device: SeatDevice,
    change: DeviceChange,
    request: &str,
    (arrival_ns, requested_ns): (u64, u64),
) -> Record {
    let mut record = state_record(
        "seat_device",
        vec![
            ("device".to_owned(), Native::Str(device.name().to_owned())),
            (
                "change".to_owned(),
                Native::Str(
                    match change {
                        DeviceChange::Bind => "bound",
                        DeviceChange::Release => "released",
                    }
                    .to_owned(),
                ),
            ),
            ("request".to_owned(), Native::Str(request.to_owned())),
        ],
        arrival_ns,
    );
    record.stamps.push(Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns: requested_ns,
        role: "requested".to_owned(),
    });
    record
}

/// What is recorded as the request for an object given back on a seat bound
/// below version 3, which has no `release`: The object is let go on this
/// side alone.
const NO_RELEASE: &str = "none: The seat is bound below version 3, which has no release, and the \
                          object was let go on this side alone";

/// The window asking to be activated with a token. A token's text is a
/// capability and is not recorded: Its length is.
fn activation_requested_record(token_source: &str, token_length: u64, arrival_ns: u64) -> Record {
    state_record(
        "activation_requested",
        vec![
            (
                "token_source".to_owned(),
                Native::Str(token_source.to_owned()),
            ),
            ("token_length".to_owned(), Native::U64(token_length)),
        ],
        arrival_ns,
    )
}

/// How long the witness waited for the keyboard focus before its duration
/// began to count, and whether it came. The two stamps are the wait's own.
fn focus_waited_record(began_ns: u64, arrived: bool, limit: Duration, arrival_ns: u64) -> Record {
    let mut record = state_record(
        "focus_waited",
        vec![
            ("arrived".to_owned(), Native::Bool(arrived)),
            (
                "limit_ms".to_owned(),
                Native::U64(u64::try_from(limit.as_millis()).unwrap_or(u64::MAX)),
            ),
        ],
        arrival_ns,
    );
    record.stamps.insert(
        0,
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: began_ns,
            role: "wait_started".to_owned(),
        },
    );
    record
}

/// The states of `xdg_toplevel.configure`, by the names the protocol gives
/// them.
const TOPLEVEL_STATES: [(u32, &str); 13] = [
    (1, "maximized"),
    (2, "fullscreen"),
    (3, "resizing"),
    (4, "activated"),
    (5, "tiled_left"),
    (6, "tiled_right"),
    (7, "tiled_top"),
    (8, "tiled_bottom"),
    (9, "suspended"),
    (10, "constrained_left"),
    (11, "constrained_right"),
    (12, "constrained_top"),
    (13, "constrained_bottom"),
];

/// A configure the compositor sent and the instrument acknowledged: The size
/// and the states it gives the window. `first` marks the one that makes the
/// window mappable. A state the protocol does not name is kept as its number.
fn configured_record(first: bool, size: (u32, u32), states: &[u32], arrival_ns: u64) -> Record {
    let named = states
        .iter()
        .map(|raw| {
            TOPLEVEL_STATES
                .iter()
                .find(|(value, _)| value == raw)
                .map_or(Native::U32(*raw), |(_, name)| {
                    Native::Str((*name).to_owned())
                })
        })
        .collect();
    state_record(
        "configured",
        vec![
            ("first".to_owned(), Native::Bool(first)),
            ("width".to_owned(), Native::U32(size.0)),
            ("height".to_owned(), Native::U32(size.1)),
            ("states".to_owned(), Native::List(named)),
        ],
        arrival_ns,
    )
}

/// The instrument committing its reaction to an event.
fn commit_record(commit: u64, after_event: Option<u64>, requested_ns: u64) -> Record {
    let mut record = Record::observed_at(
        MECHANISM,
        "commit",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("commit".to_owned(), Native::U64(commit)),
            (
                "after_event".to_owned(),
                after_event.map_or(Native::Null, Native::U64),
            ),
        ]),
        requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record
}

/// The feedback for a commit: When the compositor says the frame was shown,
/// on the clock the compositor named, and when the instrument was told.
fn presented_record(
    commit: u64,
    presented_ns: u64,
    clock_id: Option<u32>,
    refresh_ns: u32,
    sequence: u64,
    flags: u32,
    arrival_ns: u64,
) -> Record {
    let mut record = Record::observed_at(
        MECHANISM,
        "presented",
        Kind::Event,
        Native::Map(vec![
            ("commit".to_owned(), Native::U64(commit)),
            (
                "clock_id".to_owned(),
                clock_id.map_or_else(
                    || Native::not_read("the compositor sent no clock_id event"),
                    Native::U32,
                ),
            ),
            ("refresh_ns".to_owned(), Native::U32(refresh_ns)),
            ("sequence".to_owned(), Native::U64(sequence)),
            ("flags".to_owned(), Native::U32(flags)),
        ]),
        arrival_ns,
    );
    record.stamps.insert(
        0,
        Stamp {
            // The kernel's own monotonic clock when the compositor says so,
            // and otherwise whatever clock the compositor keeps.
            clock: if clock_id == Some(CLOCK_MONOTONIC) {
                ClockSource::KernelMonotonic
            } else {
                ClockSource::CompositorMonotonic
            },
            value_ns: presented_ns,
            role: "presented".to_owned(),
        },
    );
    record
}

/// The animation committing one frame: Which tick of its schedule the frame
/// is for, when that tick was due and when the commit was made, both on the
/// instrument's clock.
fn frame_record(shown: &Shown, tick: u64, deadline_ns: u64) -> Record {
    let mut record = Record::observed_at(
        ANIMATION,
        "commit",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("commit".to_owned(), Native::U64(shown.commit)),
            ("tick".to_owned(), Native::U64(tick)),
            (
                "marker".to_owned(),
                shown
                    .marker
                    .map_or(Native::Null, |marker| Native::U64(u64::from(marker))),
            ),
        ]),
        shown.requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record.stamps.insert(
        0,
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: deadline_ns,
            role: "deadline".to_owned(),
        },
    );
    record
}

/// Ticks of the animation's schedule that got no frame, with why. `late_by_ns`
/// is how far past the first of them the instrument was when it noticed.
fn deadline_missed_record(
    first_tick: u64,
    ticks: u64,
    reason: &str,
    deadline_ns: u64,
    now_ns: u64,
) -> Record {
    let mut record = Record::observed_at(
        ANIMATION,
        "deadline_missed",
        Kind::Event,
        Native::Map(vec![
            ("first_tick".to_owned(), Native::U64(first_tick)),
            ("ticks".to_owned(), Native::U64(ticks)),
            ("reason".to_owned(), Native::Str(reason.to_owned())),
            (
                "late_by_ns".to_owned(),
                Native::U64(now_ns.saturating_sub(deadline_ns)),
            ),
        ]),
        now_ns,
    );
    record.stamps.insert(
        0,
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: deadline_ns,
            role: "deadline".to_owned(),
        },
    );
    record
}

/// Whole rows of one color, as the bytes of an XRGB8888 buffer.
fn solid_row(color: u32, width: u32) -> Vec<u8> {
    color
        .to_ne_bytes()
        .iter()
        .copied()
        .cycle()
        .take(width as usize * 4)
        .collect()
}

fn unwritable(error: &std::io::Error) -> Fault {
    Fault::failed(format!("writing the window's buffer: {error}"))
}

/// Write a marker into the top left corner of a buffer, through its file.
fn draw_marker(
    backing: &File,
    stride: u32,
    cell_px: u32,
    counter: u16,
    emitter: Emitter,
) -> Result<(), Fault> {
    let grid = screen_marker::cells(counter, emitter);
    for (cell_row, cells) in grid.iter().enumerate() {
        let row = screen_marker::pixel_row(cells, cell_px);
        for line in 0..cell_px {
            let y = cell_row as u64 * u64::from(cell_px) + u64::from(line);
            backing
                .write_all_at(&row, y * u64::from(stride))
                .map_err(|error| unwritable(&error))?;
        }
    }
    Ok(())
}

/// The note of a window's keyboard focus under the runtime directory.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FocusNote {
    /// The window takes no input, or the note could not be written.
    NotLeft,
    /// The window leaves one, and has not written it yet.
    ToWrite,
    Written(std::path::PathBuf),
}

/// The note a witness window leaves, as text: Whether it has the keyboard
/// focus, what its seat last said it has (`null` before the seat has said),
/// whether the witness holds a `wl_touch`, since when on the instrument's
/// clock, and which process it is. An injector reads the focus before it
/// opens its route, and the seat's touch before its first touch step.
fn note_text(focused: bool, seat: Option<u32>, touch_held: bool, at_ns: u64) -> String {
    let capabilities = seat.map(|bits| {
        SeatDevice::ALL
            .into_iter()
            .filter(|device| bits & device.bit() != 0)
            .map(SeatDevice::name)
            .collect::<Vec<_>>()
    });
    serde_json::json!({
        "pid": std::process::id(),
        "app_id": WITNESS_WINDOW.app_id,
        "focused": focused,
        "seat_capabilities": capabilities,
        "touch_held": touch_held,
        "at_ns": at_ns,
    })
    .to_string()
}

impl Witness {
    /// Write the note of the window as it is now: Its keyboard focus and
    /// its seat. A note that cannot be written is said once, and the
    /// witness goes on.
    fn leave_note(&mut self, at_ns: u64) {
        if self.focus_note == FocusNote::NotLeft {
            return;
        }
        let text = note_text(
            self.focus_serial.is_some(),
            self.seat_capabilities,
            self.touch.is_some(),
            at_ns,
        );
        match crate::transport::machine::announce_witness(&text) {
            Ok(path) => {
                let first = self.focus_note == FocusNote::ToWrite;
                self.focus_note = FocusNote::Written(path);
                if first {
                    self.note(state_record(
                        "focus_announced",
                        vec![("announced".to_owned(), Native::Bool(true))],
                        timing::monotonic_now_ns(),
                    ));
                }
            }
            Err(fault) => {
                self.focus_note = FocusNote::NotLeft;
                self.note(state_record(
                    "focus_announced",
                    vec![("announced".to_owned(), Native::not_read(fault.message))],
                    timing::monotonic_now_ns(),
                ));
            }
        }
    }

    /// Ask the compositor to activate the window, as far as a client that
    /// has had no input can. A token the launcher left in the environment
    /// (`XDG_ACTIVATION_TOKEN`) is the proper one and is used as it is.
    /// Without one a token is asked for with the window's surface and
    /// application identifier and no serial, since a serial is of an input
    /// event and the window has had none: Whether such a token gives the
    /// focus, raises the window or only marks it as wanting attention is
    /// the compositor's to decide, and the `keyboard_enter` record, or its
    /// absence, says which.
    fn request_activation(&mut self, launcher_token: Option<String>, qh: &QueueHandle<Self>) {
        let now_ns = timing::monotonic_now_ns();
        let Some(activation) = &self.activation else {
            self.note(state_record(
                "activation_not_requested",
                vec![(
                    "reason".to_owned(),
                    Native::Str("the compositor does not advertise xdg_activation_v1".to_owned()),
                )],
                now_ns,
            ));
            return;
        };
        if let Some(token) = launcher_token.filter(|token| !token.is_empty()) {
            let length = token.len() as u64;
            activation.activate(token, &self.surface);
            self.note(activation_requested_record(
                "XDG_ACTIVATION_TOKEN of the environment",
                length,
                now_ns,
            ));
            return;
        }
        let token = activation.get_activation_token(qh, ());
        token.set_app_id(WITNESS_WINDOW.app_id.to_owned());
        token.set_surface(&self.surface);
        token.commit();
        self.note(state_record(
            "activation_token_requested",
            vec![
                ("surface".to_owned(), Native::Bool(true)),
                (
                    "serial".to_owned(),
                    Native::not_read(
                        "none was sent: A serial is of an input event, and the window has had none",
                    ),
                ),
            ],
            now_ns,
        ));
    }

    /// Whether the frames are committed on a schedule, by the animation, so
    /// that no event of the window commits one.
    fn paced(&self) -> bool {
        matches!(
            self.shows,
            Shows::Markers {
                emitter: Emitter::Animation,
                ..
            }
        )
    }

    /// Ask the seat for a device it has said it has. The request's name
    /// comes back.
    fn take_device(
        &mut self,
        device: SeatDevice,
        seat: &WlSeat,
        qh: &QueueHandle<Self>,
    ) -> &'static str {
        match device {
            SeatDevice::Pointer => {
                self.pointer = Some(seat.get_pointer(qh, ()));
                "wl_seat.get_pointer"
            }
            SeatDevice::Keyboard => {
                self.keyboard = Some(seat.get_keyboard(qh, ()));
                "wl_seat.get_keyboard"
            }
            SeatDevice::Touch => {
                self.touch = Some(seat.get_touch(qh, ()));
                "wl_seat.get_touch"
            }
        }
    }

    /// Give back the object of a device the seat no longer has. The
    /// request's name comes back.
    fn give_back(&mut self, device: SeatDevice, arrival_ns: u64) -> &'static str {
        // `release` came with version 3 of the seat's interfaces.
        let has_release = |version: u32| version >= 3;
        match device {
            SeatDevice::Pointer => match self.pointer.take() {
                Some(pointer) if has_release(pointer.version()) => {
                    pointer.release();
                    "wl_pointer.release"
                }
                _ => NO_RELEASE,
            },
            SeatDevice::Keyboard => {
                // A keyboard that is gone delivers no leave, and the window
                // can be sent no key: The focus note must not go on saying
                // the window has the focus.
                if self.focus_serial.take().is_some() {
                    self.leave_note(arrival_ns);
                }
                match self.keyboard.take() {
                    Some(keyboard) if has_release(keyboard.version()) => {
                        keyboard.release();
                        "wl_keyboard.release"
                    }
                    _ => NO_RELEASE,
                }
            }
            SeatDevice::Touch => match self.touch.take() {
                Some(touch) if has_release(touch.version()) => {
                    touch.release();
                    "wl_touch.release"
                }
                _ => NO_RELEASE,
            },
        }
    }

    fn holds(&self, device: SeatDevice) -> bool {
        match device {
            SeatDevice::Pointer => self.pointer.is_some(),
            SeatDevice::Keyboard => self.keyboard.is_some(),
            SeatDevice::Touch => self.touch.is_some(),
        }
    }

    /// Take what a seat said it has: Record it with what changed, ask for or
    /// give back each device whose capability came or went, and write the
    /// note anew. The requests are flushed before the note says the witness
    /// holds a `wl_touch`, so that an injector that waits for the note does
    /// not send a touch the compositor has no object to deliver to yet.
    fn seat_said(
        &mut self,
        raw: u32,
        arrival_ns: u64,
        (seat, conn): (&WlSeat, &Connection),
        qh: &QueueHandle<Self>,
    ) {
        let before = self.seat_capabilities.replace(raw);
        self.note(seat_capabilities_record(raw, before, arrival_ns));
        self.change_devices(raw, arrival_ns, seat, qh);
        // A flush that fails leaves the requests queued for the next
        // dispatch, which flushes again and says why it could not.
        let _ = conn.flush();
        self.leave_note(arrival_ns);
    }

    fn change_devices(&mut self, raw: u32, arrival_ns: u64, seat: &WlSeat, qh: &QueueHandle<Self>) {
        for device in SeatDevice::ALL {
            let Some(change) = device_change(raw, device, self.holds(device)) else {
                continue;
            };
            let request = match change {
                DeviceChange::Bind => self.take_device(device, seat, qh),
                DeviceChange::Release => self.give_back(device, arrival_ns),
            };
            self.note(seat_device_record(
                device,
                change,
                request,
                (arrival_ns, timing::monotonic_now_ns()),
            ));
        }
    }

    /// Keep a record, under the mechanism of the command this window is.
    fn note(&mut self, mut record: Record) {
        if record.member == "presented" || record.member == "discarded" {
            self.feedback_told += 1;
        }
        record.mechanism_id = self.mechanism.0.into();
        record.finding_prefix = self.mechanism.1.into();
        self.records.push(record);
    }

    /// Record one input event and react to it. The number it was given comes
    /// back.
    fn input(
        &mut self,
        member: &str,
        fields: Vec<(String, Native)>,
        time_ms: Option<u32>,
        arrival_ns: u64,
        qh: &QueueHandle<Self>,
    ) {
        let number = self.events as u64;
        self.events += 1;
        self.note(input_record(member, number, fields, time_ms, arrival_ns));
        self.react(Some(number), qh);
    }

    fn limit_reached(&self) -> bool {
        self.events >= self.max_events
    }

    /// One buffer of the window's size, every pixel of it `color`.
    fn canvas(&self, color: u32, index: usize, qh: &QueueHandle<Self>) -> Result<Canvas, Fault> {
        let (width, height) = self.size;
        let stride = width * 4;
        let bytes = u64::from(stride) * u64::from(height);
        let dimension = |value: u32| {
            i32::try_from(value)
                .map_err(|_| Fault::failed("the compositor asked for a window too large to draw"))
        };
        let mut backing = tempfile::tempfile().map_err(|error| unwritable(&error))?;
        let row = solid_row(color, width);
        for _ in 0..height {
            backing
                .write_all(&row)
                .map_err(|error| unwritable(&error))?;
        }
        backing.flush().map_err(|error| unwritable(&error))?;
        let size = i32::try_from(bytes)
            .map_err(|_| Fault::failed("the window is too large for one buffer"))?;
        let pool = self.shm.create_pool(backing.as_fd(), size, qh, ());
        let buffer = pool.create_buffer(
            0,
            dimension(width)?,
            dimension(height)?,
            dimension(stride)?,
            wl_shm::Format::Xrgb8888,
            qh,
            (self.generation, index),
        );
        pool.destroy();
        Ok(Canvas {
            buffer,
            backing,
            busy: false,
        })
    }

    /// The buffers of the window's size: One of each color for a window that
    /// shows colors, and three of the first color for one that shows markers.
    fn paint(&mut self, qh: &QueueHandle<Self>) -> Result<Vec<Canvas>, Fault> {
        self.generation = self.generation.wrapping_add(1);
        match self.shows {
            Shows::Colors => COLORS
                .iter()
                .enumerate()
                .map(|(index, color)| self.canvas(*color, index, qh))
                .collect(),
            Shows::Markers { .. } => (0..MARKED_CANVASES)
                .map(|index| self.canvas(COLORS[0], index, qh))
                .collect(),
        }
    }

    /// Draw the frame numbered `commit` into a buffer the compositor does not
    /// hold: The pattern's background, and the marker over it. What comes
    /// back is the buffer's index, the marker's counter when one was drawn,
    /// and the side of the square it covers.
    fn draw(
        &mut self,
        commit: u64,
        emitter: Emitter,
        pattern: Pattern,
    ) -> Result<Option<(usize, Option<u16>, u32)>, Fault> {
        let (width, height) = self.size;
        let shown = self.shown;
        let Some(canvases) = &mut self.canvases else {
            return Ok(None);
        };
        let Some(index) =
            (0..canvases.len()).find(|index| *index != shown && !canvases[*index].busy)
        else {
            return Ok(None);
        };
        let canvas = &mut canvases[index];
        let stride = width * 4;
        if pattern == Pattern::Flash {
            let row = solid_row(COLORS[(commit % 2) as usize], width);
            for y in 0..u64::from(height) {
                canvas
                    .backing
                    .write_all_at(&row, y * u64::from(stride))
                    .map_err(|error| unwritable(&error))?;
            }
        }
        let Some(cell_px) = screen_marker::cell_px_for(self.size) else {
            return Ok(Some((index, None, 0)));
        };
        let counter = (commit % 65_536) as u16;
        draw_marker(&canvas.backing, stride, cell_px, counter, emitter)?;
        Ok(Some((
            index,
            Some(counter),
            cell_px * screen_marker::MARKER_CELLS,
        )))
    }

    /// Commit the next frame, with its frame callback and, where the
    /// compositor offers it, its presentation feedback. When no frame could
    /// be made the reason comes back, in the word a record gives it: The
    /// window is not configured, every buffer is with the compositor, or a
    /// buffer could not be made or written, which is also recorded.
    fn show(&mut self, qh: &QueueHandle<Self>) -> Result<Shown, &'static str> {
        if !self.configured {
            return Err("not_configured");
        }
        if self.canvases.is_none() {
            match self.paint(qh) {
                Ok(painted) => self.canvases = Some(painted),
                Err(fault) => {
                    self.note(state_record(
                        "buffer",
                        vec![("painted".to_owned(), Native::not_read(fault.to_string()))],
                        timing::monotonic_now_ns(),
                    ));
                    return Err("buffers_not_made");
                }
            }
        }
        let commit = self.commits;
        let (index, marker, damaged) = match self.shows {
            Shows::Colors => ((self.shown + 1) % COLORS.len(), None, None),
            Shows::Markers { emitter, pattern } => match self.draw(commit, emitter, pattern) {
                Ok(Some((index, marker, side))) => (
                    index,
                    marker,
                    (pattern == Pattern::Marker && marker.is_some()).then_some(side),
                ),
                Ok(None) => return Err("no_free_buffer"),
                Err(fault) => {
                    self.note(state_record(
                        "buffer",
                        vec![("painted".to_owned(), Native::not_read(fault.to_string()))],
                        timing::monotonic_now_ns(),
                    ));
                    return Err("buffer_not_written");
                }
            },
        };
        if matches!(self.shows, Shows::Markers { .. })
            && marker.is_none()
            && self.too_small_at != Some(self.size)
        {
            self.too_small_at = Some(self.size);
            self.note(state_record(
                "marker_not_drawn",
                vec![
                    ("width".to_owned(), Native::U32(self.size.0)),
                    ("height".to_owned(), Native::U32(self.size.1)),
                    (
                        "reason".to_owned(),
                        Native::Str(
                            "the window is smaller than nine cells of six pixels each way"
                                .to_owned(),
                        ),
                    ),
                ],
                timing::monotonic_now_ns(),
            ));
        }
        let Some(canvas) = self
            .canvases
            .as_mut()
            .and_then(|canvases| canvases.get_mut(index))
        else {
            return Err("buffers_not_made");
        };
        canvas.busy = true;
        self.shown = index;
        self.commits += 1;
        self.surface.attach(Some(&canvas.buffer), 0, 0);
        match damaged.and_then(|side| i32::try_from(side).ok()) {
            Some(side) => self.surface.damage(0, 0, side, side),
            None => self.surface.damage(0, 0, i32::MAX, i32::MAX),
        }
        self.surface.frame(qh, commit);
        if let Some(presentation) = &self.presentation {
            presentation.feedback(&self.surface, qh, (commit, Arc::clone(&self.clock)));
        }
        let requested_ns = timing::monotonic_now_ns();
        self.surface.commit();
        Ok(Shown {
            commit,
            marker,
            requested_ns,
        })
    }

    /// Show the next frame, as the reaction to `after_event`. One commit is
    /// in flight at a time: An event that arrives before the frame callback
    /// of the last commit is answered when that callback comes.
    fn react(&mut self, after_event: Option<u64>, qh: &QueueHandle<Self>) {
        if !self.configured {
            return;
        }
        if self.awaiting_frame {
            self.redraw_after = after_event.or(self.redraw_after);
            return;
        }
        let shown = match self.show(qh) {
            Ok(shown) => shown,
            Err(reason) => {
                // An event that gets no frame is said to have got none, so
                // that it is not looked for in a capture.
                self.note(state_record(
                    "commit_skipped",
                    vec![
                        (
                            "after_event".to_owned(),
                            after_event.map_or(Native::Null, Native::U64),
                        ),
                        ("reason".to_owned(), Native::Str(reason.to_owned())),
                    ],
                    timing::monotonic_now_ns(),
                ));
                return;
            }
        };
        self.awaiting_frame = true;
        let mut record = commit_record(shown.commit, after_event, shown.requested_ns);
        if let (Shows::Markers { .. }, Native::Map(fields)) = (self.shows, &mut record.payload) {
            fields.push((
                "marker".to_owned(),
                shown
                    .marker
                    .map_or(Native::Null, |marker| Native::U64(u64::from(marker))),
            ));
        }
        self.note(record);
    }

    /// The animation's frame for one tick of its schedule: Committed, or
    /// recorded as a deadline it missed.
    fn present(&mut self, tick: u64, deadline_ns: u64, qh: &QueueHandle<Self>) {
        match self.show(qh) {
            Ok(shown) => self.note(frame_record(&shown, tick, deadline_ns)),
            Err(reason) => {
                let missed = deadline_missed_record(
                    tick,
                    1,
                    reason,
                    deadline_ns,
                    timing::monotonic_now_ns(),
                );
                self.note(missed);
            }
        }
    }
}

/// The compositor is done with a buffer, and it may be drawn into again.
impl Dispatch<WlBuffer, (u32, usize)> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WlBuffer,
        event: wayland_client::protocol::wl_buffer::Event,
        (generation, index): &(u32, usize),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if !matches!(event, wayland_client::protocol::wl_buffer::Event::Release)
            || *generation != state.generation
        {
            return;
        }
        if let Some(canvas) = state
            .canvases
            .as_mut()
            .and_then(|canvases| canvases.get_mut(*index))
        {
            canvas.busy = false;
        }
    }
}

/// The clock `wp_presentation` names, kept apart from the client's state so
/// that the feedback can read it.
#[derive(Default)]
struct PresentationClock(std::sync::Mutex<Option<u32>>);

impl Dispatch<WpPresentation, Arc<PresentationClock>> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WpPresentation,
        event: wp_presentation::Event,
        clock: &Arc<PresentationClock>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            if let Ok(mut named) = clock.0.lock() {
                *named = Some(clk_id);
            }
            state.note(state_record(
                "presentation_clock",
                vec![("clock_id".to_owned(), Native::U32(clk_id))],
                timing::monotonic_now_ns(),
            ));
        }
    }
}

impl Dispatch<WpPresentationFeedback, (u64, Arc<PresentationClock>)> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        (commit, clock): &(u64, Arc<PresentationClock>),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        match event {
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                seq_hi,
                seq_lo,
                flags,
            } => {
                let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                let presented_ns = seconds
                    .saturating_mul(1_000_000_000)
                    .saturating_add(u64::from(tv_nsec));
                let clock_id = clock.0.lock().ok().and_then(|named| *named);
                let flags: u32 = match flags {
                    WEnum::Value(known) => known.bits(),
                    WEnum::Unknown(raw) => raw,
                };
                state.note(presented_record(
                    *commit,
                    presented_ns,
                    clock_id,
                    refresh,
                    (u64::from(seq_hi) << 32) | u64::from(seq_lo),
                    flags,
                    arrival_ns,
                ));
            }
            wp_presentation_feedback::Event::Discarded => state.note(state_record(
                "discarded",
                vec![("commit".to_owned(), Native::U64(*commit))],
                arrival_ns,
            )),
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, u64> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WlCallback,
        event: wl_callback::Event,
        commit: &u64,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { callback_data } = event {
            let arrival_ns = timing::monotonic_now_ns();
            let mut record = state_record(
                "frame_callback",
                vec![
                    ("commit".to_owned(), Native::U64(*commit)),
                    ("time_ms".to_owned(), Native::U32(callback_data)),
                ],
                arrival_ns,
            );
            record.stamps.insert(0, event_time(callback_data));
            state.note(record);
            state.awaiting_frame = false;
            if let Some(after) = state.redraw_after.take() {
                state.react(Some(after), qh);
            }
        }
    }
}

impl Dispatch<XdgWmBase, ()> for Witness {
    fn event(
        _state: &mut Self,
        base: &XdgWmBase,
        event: xdg_wm_base::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for Witness {
    fn event(
        state: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            let first = !state.configured;
            state.configured = true;
            let record = configured_record(
                first,
                state.size,
                &state.pending_states,
                timing::monotonic_now_ns(),
            );
            state.note(record);
            // A window is shown once it has a buffer, and a resized one needs
            // one of the new size.
            if !state.paced() && (first || state.canvases.is_none()) {
                state.react(None, qh);
            }
        }
    }
}

impl Dispatch<XdgToplevel, ()> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &XdgToplevel,
        event: xdg_toplevel::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                // The states are an array of 32-bit numbers in the byte order
                // of the machine.
                state.pending_states = states
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|raw| u32::from_ne_bytes(*raw))
                    .collect();
                let wanted = match (u32::try_from(width), u32::try_from(height)) {
                    (Ok(width), Ok(height)) if width > 0 && height > 0 => (width, height),
                    // Zero leaves the size to the client.
                    _ => DEFAULT_SIZE,
                };
                if wanted != state.size {
                    state.size = wanted;
                    state.canvases = None;
                }
            }
            xdg_toplevel::Event::Close => {
                state.closed = true;
                state.note(state_record(
                    "window_closed",
                    Vec::new(),
                    timing::monotonic_now_ns(),
                ));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for Witness {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _data: &(),
        conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        match event {
            wl_seat::Event::Capabilities { capabilities } => {
                state.seat_said(capabilities.into(), arrival_ns, (seat, conn), qh);
            }
            wl_seat::Event::Name { name } => state.note(state_record(
                "seat_name",
                vec![("name".to_owned(), Native::Str(name))],
                arrival_ns,
            )),
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WlKeyboard,
        event: wl_keyboard::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        match event {
            wl_keyboard::Event::Keymap { format, size, .. } => {
                let format: u32 = format.into();
                // The keymap is a file the compositor hands over. It says
                // what layout the seat's keys are read with, and is recorded
                // as handed over, not read.
                state.note(state_record(
                    "keymap",
                    vec![
                        ("format".to_owned(), Native::U32(format)),
                        ("size".to_owned(), Native::U32(size)),
                        (
                            "fd".to_owned(),
                            Native::OpaqueRes {
                                kind: ResKind::Snapshotable,
                                meta: Vec::new(),
                            },
                        ),
                    ],
                    arrival_ns,
                ));
            }
            wl_keyboard::Event::Enter { serial, keys, .. } => {
                state.focus_serial = Some(serial);
                state.leave_note(arrival_ns);
                state.note(state_record(
                    "keyboard_enter",
                    vec![
                        ("serial".to_owned(), Native::U32(serial)),
                        ("keys_down".to_owned(), Native::U64((keys.len() / 4) as u64)),
                    ],
                    arrival_ns,
                ));
            }
            wl_keyboard::Event::Leave { serial, .. } => {
                state.focus_serial = None;
                state.leave_note(arrival_ns);
                state.note(state_record(
                    "keyboard_leave",
                    vec![("serial".to_owned(), Native::U32(serial))],
                    arrival_ns,
                ));
            }
            wl_keyboard::Event::Key {
                serial,
                time,
                key,
                state: key_state,
            } => state.input(
                "key",
                vec![
                    ("serial".to_owned(), Native::U32(serial)),
                    ("key".to_owned(), Native::U32(key)),
                    ("state".to_owned(), pressed_or_released(key_state.into())),
                ],
                Some(time),
                arrival_ns,
                qh,
            ),
            wl_keyboard::Event::Modifiers {
                serial,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => state.note(state_record(
                "modifiers",
                vec![
                    ("serial".to_owned(), Native::U32(serial)),
                    ("depressed".to_owned(), Native::U32(mods_depressed)),
                    ("latched".to_owned(), Native::U32(mods_latched)),
                    ("locked".to_owned(), Native::U32(mods_locked)),
                    ("group".to_owned(), Native::U32(group)),
                ],
                arrival_ns,
            )),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WlPointer,
        event: wl_pointer::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        let position = |x: f64, y: f64| {
            vec![
                ("x".to_owned(), Native::F64(x)),
                ("y".to_owned(), Native::F64(y)),
            ]
        };
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            } => state.note(state_record(
                "pointer_enter",
                position(surface_x, surface_y),
                arrival_ns,
            )),
            wl_pointer::Event::Leave { .. } => {
                state.note(state_record("pointer_leave", Vec::new(), arrival_ns));
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => state.input(
                "motion",
                position(surface_x, surface_y),
                Some(time),
                arrival_ns,
                qh,
            ),
            wl_pointer::Event::Button {
                serial,
                time,
                button,
                state: button_state,
            } => state.input(
                "button",
                vec![
                    ("serial".to_owned(), Native::U32(serial)),
                    ("button".to_owned(), Native::U32(button)),
                    ("state".to_owned(), pressed_or_released(button_state.into())),
                ],
                Some(time),
                arrival_ns,
                qh,
            ),
            wl_pointer::Event::Axis { time, axis, value } => state.input(
                "axis",
                vec![
                    ("axis".to_owned(), axis_name(axis.into())),
                    ("value".to_owned(), Native::F64(value)),
                ],
                Some(time),
                arrival_ns,
                qh,
            ),
            wl_pointer::Event::AxisDiscrete { axis, discrete } => state.note(state_record(
                "axis_discrete",
                vec![
                    ("axis".to_owned(), axis_name(axis.into())),
                    ("discrete".to_owned(), Native::I32(discrete)),
                ],
                arrival_ns,
            )),
            wl_pointer::Event::Frame => {
                state.note(state_record("pointer_frame", Vec::new(), arrival_ns));
            }
            _ => {}
        }
    }
}

/// A touch point's place on the surface, as `wl_touch` gives it.
fn touch_point(id: i32, place: Option<(f64, f64)>) -> Vec<(String, Native)> {
    let mut fields = vec![("id".to_owned(), Native::I32(id))];
    if let Some((x, y)) = place {
        fields.push(("x".to_owned(), Native::F64(x)));
        fields.push(("y".to_owned(), Native::F64(y)));
    }
    fields
}

/// A touchscreen's events as the window receives them. A finger going down,
/// moving and coming up are input events, numbered with the keys and the
/// pointer's, and each carries the id the compositor gave the touch point.
/// The frame that groups them, a cancel, and the shape and orientation a
/// compositor sends for a contact are recorded beside them as they come.
impl Dispatch<WlTouch, ()> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WlTouch,
        event: wl_touch::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        match event {
            wl_touch::Event::Down {
                serial,
                time,
                id,
                x,
                y,
                ..
            } => {
                let mut fields = vec![("serial".to_owned(), Native::U32(serial))];
                fields.extend(touch_point(id, Some((x, y))));
                state.input("touch_down", fields, Some(time), arrival_ns, qh);
            }
            wl_touch::Event::Motion { time, id, x, y } => state.input(
                "touch_motion",
                touch_point(id, Some((x, y))),
                Some(time),
                arrival_ns,
                qh,
            ),
            wl_touch::Event::Up { serial, time, id } => {
                let mut fields = vec![("serial".to_owned(), Native::U32(serial))];
                fields.extend(touch_point(id, None));
                state.input("touch_up", fields, Some(time), arrival_ns, qh);
            }
            wl_touch::Event::Frame => {
                state.note(state_record("touch_frame", Vec::new(), arrival_ns));
            }
            wl_touch::Event::Cancel => {
                state.note(state_record("touch_cancel", Vec::new(), arrival_ns));
            }
            wl_touch::Event::Shape { id, major, minor } => {
                let mut fields = touch_point(id, None);
                fields.push(("major".to_owned(), Native::F64(major)));
                fields.push(("minor".to_owned(), Native::F64(minor)));
                state.note(state_record("touch_shape", fields, arrival_ns));
            }
            wl_touch::Event::Orientation { id, orientation } => {
                let mut fields = touch_point(id, None);
                fields.push(("orientation".to_owned(), Native::F64(orientation)));
                state.note(state_record("touch_orientation", fields, arrival_ns));
            }
            _ => {}
        }
    }
}

/// The surface entering and leaving an output is what says the window is
/// somewhere it can be seen. The output is named by the registry's name for
/// its global, which is what the instrument bound it by.
impl Dispatch<WlSurface, ()> for Witness {
    fn event(
        state: &mut Self,
        _proxy: &WlSurface,
        event: wl_surface::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        let on_output = |output: &WlOutput| {
            vec![(
                "output_global".to_owned(),
                state
                    .outputs
                    .iter()
                    .find(|(_, bound)| bound == output)
                    .map_or(Native::Null, |(global, _)| Native::U32(*global)),
            )]
        };
        match event {
            wl_surface::Event::Enter { output } => {
                let fields = on_output(&output);
                state.note(state_record("surface_enter", fields, arrival_ns));
            }
            wl_surface::Event::Leave { output } => {
                let fields = on_output(&output);
                state.note(state_record("surface_leave", fields, arrival_ns));
            }
            _ => {}
        }
    }
}

delegate_noop!(Witness: ignore WlCompositor);
/// An output's name, which is what `--output` is matched against. Nothing
/// else of an output is this window's to record.
impl Dispatch<WlOutput, ()> for Witness {
    fn event(
        state: &mut Self,
        proxy: &WlOutput,
        event: wl_output::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some((global, _)) = state.outputs.iter().find(|(_, bound)| bound == proxy)
        {
            state.output_names.push((*global, name));
        }
    }
}
delegate_noop!(Witness: ignore WlShm);
delegate_noop!(Witness: ignore WlShmPool);
delegate_noop!(Witness: ignore XdgActivationV1);

impl Dispatch<XdgActivationTokenV1, ()> for Witness {
    fn event(
        state: &mut Self,
        proxy: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            let arrival_ns = timing::monotonic_now_ns();
            let length = token.len() as u64;
            if let Some(activation) = &state.activation {
                activation.activate(token, &state.surface);
            }
            proxy.destroy();
            state.note(activation_requested_record(
                "a token asked for without an input serial",
                length,
                arrival_ns,
            ));
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Witness {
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

/// Dispatch the window's events for the duration asked for, which is the
/// command's requested window, or until the window is closed, the event limit
/// is reached or the command is told to end.
///
/// A window that is covered, or that the compositor has not given the focus,
/// records nothing, and a person watching the run can do something about it
/// while it lasts. So the first look comes after a few seconds: A window
/// without the keyboard focus by then is recorded as `focus_awaited`, and the
/// person is told.
fn record_while_open(
    display: &mut wayland::Session<Witness>,
    state: &mut Witness,
    plan: &Plan,
    tell_person: bool,
    window: &RequestedWindow,
) -> Result<(), Fault> {
    let over = |s: &Witness| s.closed || s.limit_reached() || window.is_cut();
    let focused = |s: &Witness| s.focus_serial.is_some();
    // The wait for the focus is a window of its own, asked for with
    // --wait-focus, so that the duration counts from when keys can arrive.
    if let Some(limit) = plan.wait_focus {
        let began_ns = timing::monotonic_now_ns();
        {
            let _waiting = window.open(limit);
            display.dispatch_until(state, Instant::now() + limit, |s| over(s) || focused(s))?;
        }
        let arrived = focused(state);
        state.note(focus_waited_record(
            began_ns,
            arrived,
            limit,
            timing::monotonic_now_ns(),
        ));
        if tell_person && !arrived && !over(state) {
            eprintln!(
                "The witness window was not given the keyboard focus within {} seconds. It goes \
                 on recording; an injector told to wait for it (--wait-witness) sends nothing \
                 while it has none.",
                limit.as_secs()
            );
        }
    }
    let _open = window.open(plan.duration);
    let deadline = Instant::now() + plan.duration;

    let first_look = deadline.min(Instant::now() + FOCUS_NOTICE_AFTER);
    display.dispatch_until(state, first_look, |s| over(s) || focused(s))?;
    if !focused(state) && !over(state) && Instant::now() < deadline {
        if tell_person {
            eprintln!(
                "The witness window has not been given the keyboard focus yet. It may be \
                 behind another window or a dialog; click it, or close what covers it."
            );
        }
        state.note(state_record(
            "focus_awaited",
            vec![(
                "after_ms".to_owned(),
                Native::U64(FOCUS_NOTICE_AFTER.as_millis() as u64),
            )],
            timing::monotonic_now_ns(),
        ));
    }
    // A long run writes out what has arrived a few times a second, between
    // two waits on the display, so that no event's stamp waits on the file.
    while !over(state) && Instant::now() < deadline {
        let slice = deadline.min(Instant::now() + SPILL_EVERY);
        display.dispatch_until(state, slice, over)?;
        window.spill(&mut state.records);
    }
    Ok(())
}

/// How often the witness hands what it recorded to a long run's stream.
const SPILL_EVERY: Duration = Duration::from_millis(250);

/// How the witness ended, in the word its last record carries.
fn ended_how(state: &Witness, window: &RequestedWindow) -> &'static str {
    use crate::capture::CutShortBy;
    if state.closed {
        return "window_closed";
    }
    if state.limit_reached() {
        return "event_limit_reached";
    }
    match window.cut() {
        Some(CutShortBy::CommandTimeLimit) => "cut_short_by_time_limit",
        Some(CutShortBy::Interrupted) => "cut_short_by_interrupt",
        Some(CutShortBy::Terminated) => "cut_short_by_termination",
        Some(CutShortBy::SizeCap) => "cut_short_by_size_cap",
        Some(CutShortBy::WriteFailed) => "cut_short_by_write_failure",
        Some(CutShortBy::UntilFile) => "ended_by_until_file",
        None => "duration_elapsed",
    }
}

/// The round trip that brings the window's first configure event. One the
/// compositor did not answer is a record and a timeout.
fn first_configure(
    display: &mut wayland::Session<Witness>,
    state: &mut Witness,
    window: &RequestedWindow,
) -> Result<(), Fault> {
    let unanswered =
        display.roundtrip_within(state, "the window's first configure", || window.is_cut())?;
    if let Some(unanswered) = unanswered {
        state.note(unanswered.record(MECHANISM, timing::monotonic_now_ns()));
        return Err(unanswered.fault());
    }
    Ok(())
}

/// A window of the toolkit, opened and configured: The connection, the
/// client's state and the objects that are destroyed when it is done.
struct Opened {
    display: wayland::Session<Witness>,
    state: Witness,
    toplevel: XdgToplevel,
    xdg_surface: XdgSurface,
}

impl Opened {
    /// Take the window down and hand back what was recorded.
    fn close(mut self, ended: Record) -> Vec<Record> {
        if let FocusNote::Written(note) = &self.state.focus_note {
            crate::transport::machine::withdraw_load(note);
        }
        self.state.note(ended);
        self.toplevel.destroy();
        self.xdg_surface.destroy();
        self.state.surface.destroy();
        let _ = self.display.conn.flush();
        self.state.records
    }
}

/// Pick the output a window is to be put on: The one of that name. A name
/// no output has is an answer of its own, with the names that are there.
fn output_named(names: &[(u32, String)], wanted: &str) -> Result<u32, Fault> {
    names
        .iter()
        .find(|(_, name)| name == wanted)
        .map(|(global, _)| *global)
        .ok_or_else(|| {
            let listed: Vec<&str> = names.iter().map(|(_, name)| name.as_str()).collect();
            Fault::not_available(format!(
                "no output is named `{wanted}`. Outputs that gave a name: {}",
                if listed.is_empty() {
                    "none".to_owned()
                } else {
                    listed.join(", ")
                }
            ))
        })
}

/// Ask the compositor to make the window fill the output of this name. A
/// client cannot place a window any other way: An output is named only in
/// the request for fullscreen. The outputs tell their names in answer to
/// being bound, which one round trip brings.
fn place_on_output(
    display: &mut wayland::Session<Witness>,
    state: &mut Witness,
    toplevel: &XdgToplevel,
    wanted: &str,
    window: &RequestedWindow,
) -> Result<(), Fault> {
    let unanswered =
        display.roundtrip_within(state, "the names of the outputs", || window.is_cut())?;
    if let Some(unanswered) = unanswered {
        state.note(unanswered.record(MECHANISM, timing::monotonic_now_ns()));
        return Err(unanswered.fault());
    }
    let global = output_named(&state.output_names, wanted)?;
    let output = state
        .outputs
        .iter()
        .find(|(bound, _)| *bound == global)
        .map(|(_, output)| output.clone());
    toplevel.set_fullscreen(output.as_ref());
    state.note(state_record(
        "placed_on_output",
        vec![
            ("output".to_owned(), Native::Str(wanted.to_owned())),
            ("output_global".to_owned(), Native::U32(global)),
        ],
        timing::monotonic_now_ns(),
    ));
    Ok(())
}

/// What a window is opened to do.
#[derive(Debug, Clone, Copy)]
struct Opening<'a> {
    identity: Identity,
    shows: Shows,
    /// The output to fill, by the name `wl_output` gives it.
    output: Option<&'a str>,
    fullscreen: bool,
    /// Bind the seat, so that the compositor delivers input to the window.
    takes_input: bool,
    max_events: usize,
}

/// The instrument asking for its window: What it is called, and what it is
/// to show.
fn window_requested_record(opening: Opening<'_>, presentation_feedback: bool) -> Record {
    let mut requested = vec![
        (
            "title".to_owned(),
            Native::Str(opening.identity.title.to_owned()),
        ),
        (
            "app_id".to_owned(),
            Native::Str(opening.identity.app_id.to_owned()),
        ),
        (
            "fullscreen".to_owned(),
            Native::Bool(opening.fullscreen || opening.output.is_some()),
        ),
        (
            "output".to_owned(),
            opening
                .output
                .map_or(Native::Null, |name| Native::Str(name.to_owned())),
        ),
        (
            "presentation_feedback".to_owned(),
            Native::Bool(presentation_feedback),
        ),
    ];
    if let Shows::Markers { emitter, pattern } = opening.shows {
        requested.push((
            "markers".to_owned(),
            Native::Map(vec![
                (
                    "emitter".to_owned(),
                    Native::Str(emitter.label().to_owned()),
                ),
                (
                    "pattern".to_owned(),
                    Native::Str(pattern.label().to_owned()),
                ),
                ("cell_px".to_owned(), Native::U32(screen_marker::CELL_PX)),
            ]),
        ));
    }
    state_record("window_requested", requested, timing::monotonic_now_ns())
}

/// Open a window and wait for the configure that makes it mappable.
///
/// This blocks on the display socket. Call it from a blocking task.
fn open_window(opening: Opening<'_>, window: &RequestedWindow) -> Result<Opened, FellShort> {
    let mut display = wayland::connect::<Witness>()?;
    let qh = display.handle();

    let compositor: WlCompositor = display.bind(1..=6, ())?;
    let shm: WlShm = display.bind(1..=1, ())?;
    let base: XdgWmBase = display.bind(1..=6, ())?;
    // Kept bound for as long as the window is open: A seat that is dropped
    // delivers nothing.
    let seat: Option<WlSeat> = if opening.takes_input {
        Some(display.bind(1..=7, ())?)
    } else {
        None
    };
    // Where the compositor has it, the witness asks to be activated.
    let activation: Option<XdgActivationV1> = if opening.takes_input {
        display.bind(1..=1, ()).ok()
    } else {
        None
    };
    let clock = Arc::new(PresentationClock::default());
    // A compositor without it gives no feedback, and the frame callback is
    // then all that says a frame went out.
    let presentation: Option<WpPresentation> = display.bind(1..=1, Arc::clone(&clock)).ok();
    // A surface is told which outputs it is on only for outputs the client
    // has bound.
    let outputs: Vec<(u32, WlOutput)> = display
        .advertised()
        .into_iter()
        .filter(|global| global.interface == "wl_output")
        .map(|global| {
            let output =
                display
                    .globals
                    .registry()
                    .bind(global.name, global.version.min(4), &qh, ());
            (global.name, output)
        })
        .collect();

    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_title(opening.identity.title.to_owned());
    toplevel.set_app_id(opening.identity.app_id.to_owned());
    // On a named output the window is made fullscreen there, once the
    // outputs have said their names.
    if opening.fullscreen && opening.output.is_none() {
        toplevel.set_fullscreen(None);
    }

    let requested = window_requested_record(opening, presentation.is_some());
    let mut state = Witness {
        mechanism: opening.identity.mechanism,
        shows: opening.shows,
        records: Vec::new(),
        surface,
        shm,
        presentation,
        clock,
        size: DEFAULT_SIZE,
        canvases: None,
        generation: 0,
        shown: 0,
        too_small_at: None,
        configured: false,
        pending_states: Vec::new(),
        focus_serial: None,
        focus_note: if opening.takes_input {
            FocusNote::ToWrite
        } else {
            FocusNote::NotLeft
        },
        activation,
        closed: false,
        events: 0,
        max_events: opening.max_events,
        commits: 0,
        feedback_told: 0,
        awaiting_frame: false,
        redraw_after: None,
        keyboard: None,
        pointer: None,
        touch: None,
        seat_capabilities: None,
        outputs,
        output_names: Vec::new(),
        _seat: seat,
    };
    state.note(requested);
    if let Some(wanted) = opening.output
        && let Err(fault) = place_on_output(&mut display, &mut state, &toplevel, wanted, window)
    {
        return Err(FellShort::after(state.records, fault));
    }
    // The first commit has no buffer: It asks for the configure event.
    state.surface.commit();
    if let Err(fault) = first_configure(&mut display, &mut state, window) {
        return Err(FellShort::after(state.records, fault));
    }
    Ok(Opened {
        display,
        state,
        toplevel,
        xdg_surface,
    })
}

/// Open the window and record what arrives until the time is up, the window
/// is closed or the event limit is reached.
///
/// This blocks on the display socket. Call it from a blocking task.
fn witness(
    plan: &Plan,
    tell_person: bool,
    window: &RequestedWindow,
) -> Result<Vec<Record>, FellShort> {
    let shows = if plan.markers {
        Shows::Markers {
            emitter: Emitter::Witness,
            pattern: Pattern::Marker,
        }
    } else {
        Shows::Colors
    };
    let mut opened = open_window(
        Opening {
            identity: WITNESS_WINDOW,
            shows,
            output: plan.output.as_deref(),
            fullscreen: plan.fullscreen,
            takes_input: true,
            max_events: plan.max_events,
        },
        window,
    )?;

    // The note says "no focus" until a keyboard_enter comes, so that an
    // injector that waits for a witness does not take an older note's word.
    opened.state.leave_note(timing::monotonic_now_ns());
    let launcher_token = crate::transport::host::env_var("XDG_ACTIVATION_TOKEN");
    let qh = opened.display.handle();
    opened.state.request_activation(launcher_token, &qh);

    if tell_person {
        eprintln!(
            "The witness window is open (\"{}\"). It records for {} seconds, or until it is \
             closed. Keys reach it while it has the focus, and pointer events while the pointer \
             is over it.",
            WITNESS_WINDOW.title,
            plan.duration.as_secs()
        );
        if plan.markers {
            eprintln!(
                "Its top left corner shows a marker that changes with each event. Keep the \
                 pointer and other windows off it while a capture reads it."
            );
        }
    }
    if let Err(fault) = record_while_open(
        &mut opened.display,
        &mut opened.state,
        plan,
        tell_person,
        window,
    ) {
        // What arrived before the connection broke is still what arrived.
        return Err(FellShort::after(opened.state.records, fault));
    }

    let how = ended_how(&opened.state, window);
    let ended = state_record(
        "witness_ended",
        vec![
            ("how".to_owned(), Native::Str(how.to_owned())),
            (
                "input_events".to_owned(),
                Native::U64(opened.state.events as u64),
            ),
        ],
        timing::monotonic_now_ns(),
    );
    Ok(opened.close(ended))
}

/// The highest rate an animation is asked for. Above it a tick is shorter
/// than the time a commit of a full window takes to write.
pub(crate) const HIGHEST_RATE: u32 = 240;

/// Commit a frame for each tick of the schedule until the duration ends, the
/// window is closed or the command is told to end. Tick `n` is due `n`
/// periods after the first. A tick the instrument reaches more than a period
/// late gets no frame: It and the ticks passed with it are recorded as
/// missed, and the schedule goes on from the tick that is due next, so that a
/// late wake is never made up for with a burst.
fn present_on_schedule(
    opened: &mut Opened,
    plan: &AnimationPlan,
    window: &RequestedWindow,
) -> Result<(), Fault> {
    let _open = window.open(plan.duration);
    let qh = opened.display.handle();
    let period_ns = 1_000_000_000 / u64::from(plan.rate.clamp(1, HIGHEST_RATE));
    let began_ns = timing::monotonic_now_ns();
    let ends_ns =
        began_ns.saturating_add(u64::try_from(plan.duration.as_nanos()).unwrap_or(u64::MAX));
    let over = |state: &Witness| state.closed || window.is_cut();
    let mut tick = 0u64;
    loop {
        let due_ns = began_ns + tick * period_ns;
        if due_ns >= ends_ns || over(&opened.state) {
            return Ok(());
        }
        // The events of the frames before this one are read while the tick
        // is waited for, each stamped as it arrives.
        loop {
            let now_ns = timing::monotonic_now_ns();
            if now_ns >= due_ns || over(&opened.state) {
                break;
            }
            let wait = Duration::from_nanos(due_ns - now_ns);
            opened.display.dispatch_once(&mut opened.state, wait, &[])?;
        }
        if over(&opened.state) {
            return Ok(());
        }
        let now_ns = timing::monotonic_now_ns();
        let passed = now_ns.saturating_sub(due_ns) / period_ns;
        if passed > 0 {
            let missed = deadline_missed_record(tick, passed, "woke_late", due_ns, now_ns);
            opened.state.note(missed);
            tick += passed;
            continue;
        }
        opened.state.present(tick, due_ns, &qh);
        tick += 1;
        // The records of the frames before this one are whole.
        window.spill(&mut opened.state.records);
    }
}

/// Open the animation's window and present on its schedule.
///
/// This blocks on the display socket. Call it from a blocking task.
fn animate(
    plan: &AnimationPlan,
    tell_person: bool,
    window: &RequestedWindow,
) -> Result<Vec<Record>, FellShort> {
    let mut opened = open_window(
        Opening {
            identity: ANIMATION_WINDOW,
            shows: Shows::Markers {
                emitter: Emitter::Animation,
                pattern: plan.pattern,
            },
            output: plan.output.as_deref(),
            fullscreen: plan.fullscreen,
            takes_input: false,
            // It takes no input, so no number of events ends it.
            max_events: usize::MAX,
        },
        window,
    )?;
    let action = Record::observed_now(
        ANIMATION,
        "action",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("action".to_owned(), Native::Str("animate".to_owned())),
            ("rate_hz".to_owned(), Native::U32(plan.rate)),
            (
                "period_ns".to_owned(),
                Native::U64(1_000_000_000 / u64::from(plan.rate.clamp(1, HIGHEST_RATE))),
            ),
            (
                "pattern".to_owned(),
                Native::Str(plan.pattern.label().to_owned()),
            ),
            (
                "duration_ms".to_owned(),
                Native::U64(u64::try_from(plan.duration.as_millis()).unwrap_or(u64::MAX)),
            ),
        ]),
    );
    opened.state.note(action);
    if tell_person {
        eprintln!(
            "The animation window is open (\"{}\"). It presents {} frames a second for {} \
             seconds, or until it is closed. Keep the pointer and other windows off the marker \
             in its top left corner while a capture reads it.",
            ANIMATION_WINDOW.title,
            plan.rate,
            plan.duration.as_secs()
        );
    }
    if let Err(fault) = present_on_schedule(&mut opened, plan, window) {
        return Err(FellShort::after(opened.state.records, fault));
    }
    // The feedback of the last frames is still on its way.
    let settle = Instant::now() + LAST_FEEDBACK_WAIT;
    let commits = opened.state.commits;
    // Counted as they were recorded: A long run has written most of the
    // records out by now.
    let told = |state: &Witness| state.feedback_told >= commits;
    if opened.state.presentation.is_some() && !window.is_cut() {
        let waited = opened
            .display
            .dispatch_until(&mut opened.state, settle, |state| {
                state.closed || told(state)
            });
        if let Err(fault) = waited {
            return Err(FellShort::after(opened.state.records, fault));
        }
    }

    let how = ended_how(&opened.state, window);
    let ended = state_record(
        "animation_ended",
        vec![
            ("how".to_owned(), Native::Str(how.to_owned())),
            ("commits".to_owned(), Native::U64(opened.state.commits)),
        ],
        timing::monotonic_now_ns(),
    );
    Ok(opened.close(ended))
}

/// How long the feedback of an animation's last frames is waited for once
/// its schedule has ended.
const LAST_FEEDBACK_WAIT: Duration = Duration::from_millis(250);

/// How long the window may go without the keyboard focus before a person is
/// told.
const FOCUS_NOTICE_AFTER: Duration = Duration::from_secs(3);

/// What a window of the toolkit is run to do.
#[derive(Debug, Clone)]
enum Run {
    Witness(Plan),
    Animation(AnimationPlan),
}

struct WitnessDissector {
    descriptor: Descriptor,
    run: Run,
    tell_person: bool,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for WitnessDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let (run, tell_person) = (self.run.clone(), self.tell_person);
        let window = Arc::clone(&self.window);
        tokio::task::spawn_blocking(move || match run {
            Run::Witness(plan) => witness(&plan, tell_person, &window),
            Run::Animation(plan) => animate(&plan, tell_person, &window),
        })
        .await
        .map_err(|e| Fault::failed(format!("the window's task did not finish: {e}")))?
    }
}

fn dissector_for(
    plan: Plan,
    tell_person: bool,
    window: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(WitnessDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "input",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
        run: Run::Witness(plan),
        tell_person,
        window,
    })
}

/// The animation, as the driver `dsido screen animate` runs. It declares its
/// side effects: It changes what the screen shows for as long as it runs.
pub(crate) fn animator(
    plan: AnimationPlan,
    tell_person: bool,
    window: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(WitnessDissector {
        descriptor: Descriptor {
            mechanism_id: ANIMATION.0,
            function: "capture",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: ANIMATION.1,
            gates: Gates {
                side_effects: true,
                ..Gates::NONE
            },
        },
        run: Run::Animation(plan),
        tell_person,
        window,
    })
}

/// `input witness`: Open the window, record, and say what arrived. The time
/// the window is open is the window that was asked for, and is not counted
/// against `--timeout`. A run that the limit or a signal ends still writes
/// what it recorded.
pub(crate) async fn run(
    tool: &'static str,
    args: &WitnessArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let stream = args.soak.plan(sink, "input witness")?;
    let plan = Plan {
        duration: stream
            .as_ref()
            .map_or(Duration::from_secs(args.duration), |long| long.duration),
        output: args.output.clone(),
        fullscreen: args.fullscreen,
        // A long run is ended by its time and not by a count of events,
        // unless the line names one.
        max_events: args.max_events.unwrap_or(if stream.is_some() {
            usize::MAX
        } else {
            DEFAULT_MAX_EVENTS
        }),
        markers: args.markers,
        wait_focus: args.wait_focus,
    };
    let mut dissector = dissector_for(plan, !sink.json, Arc::clone(&bounds.window));
    let budget = bounds.working_time();
    if let Some(stream) = &stream {
        return dissector::stream_within(tool, dissector.as_mut(), &budget, stream)
            .await?
            .finish(sink.json);
    }
    let taken = dissector::capture_within(tool, dissector.as_mut(), &budget)
        .await
        .or_fault()?;
    let seen = closed_loop::witnessed(&taken.capture.records);
    if !sink.emit(&taken.capture.with_summary(&seen))? {
        print!("{}", closed_loop::witnessed_text(&seen));
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(value: Option<&Native>) -> Vec<&str> {
        value
            .and_then(Native::as_list)
            .map(|listed| listed.iter().filter_map(Native::as_str).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_device_is_asked_for_when_its_capability_comes_and_given_back_when_it_goes() {
        use DeviceChange::{Bind, Release};
        let touch = SeatDevice::Touch;
        // The seat has it and the witness holds none: Ask.
        assert_eq!(device_change(7, touch, false), Some(Bind));
        // The seat has it and the witness holds one: Nothing.
        assert_eq!(device_change(7, touch, true), None);
        // The seat no longer has it: Give back what is held.
        assert_eq!(device_change(3, touch, true), Some(Release));
        assert_eq!(device_change(3, touch, false), None);
        // Each device goes by its own bit.
        assert_eq!(device_change(3, SeatDevice::Pointer, false), Some(Bind));
        assert_eq!(device_change(4, SeatDevice::Keyboard, true), Some(Release));
        assert_eq!(
            SeatDevice::ALL.map(SeatDevice::bit),
            [1, 2, 4],
            "the bits of wl_seat.capability"
        );
    }

    /// The seat of the run of 2026-11-28: No touch, then the tap's device,
    /// then none again, then the drag's device. The witness holds a
    /// `wl_touch` of each device's own time and never one of the time
    /// before.
    #[test]
    fn a_touch_capability_that_comes_twice_is_asked_for_twice() {
        let mut held = false;
        let mut did = Vec::new();
        for capabilities in [3, 7, 3, 7, 7] {
            let change = device_change(capabilities, SeatDevice::Touch, held);
            match change {
                Some(DeviceChange::Bind) => held = true,
                Some(DeviceChange::Release) => held = false,
                None => {}
            }
            did.push(change);
        }
        assert_eq!(
            did,
            [
                None,
                Some(DeviceChange::Bind),
                Some(DeviceChange::Release),
                Some(DeviceChange::Bind),
                None
            ]
        );
    }

    #[test]
    fn what_a_seat_said_is_recorded_with_what_it_gained_and_lost() {
        // The first word: Everything the seat has is gained.
        let first = seat_capabilities_record(3, None, 10);
        assert_eq!(first.member, "seat_capabilities");
        assert_eq!(first.instrument_arrival_ns, 10);
        assert_eq!(
            names(first.payload.at(&["capabilities", "names"])),
            ["pointer", "keyboard"]
        );
        assert_eq!(names(first.field("gained")), ["pointer", "keyboard"]);
        let nothing: [&str; 0] = [];
        assert_eq!(names(first.field("lost")), nothing);
        // A touch device appears, and goes.
        let came = seat_capabilities_record(7, Some(3), 20);
        assert_eq!(names(came.field("gained")), ["touch"]);
        assert_eq!(names(came.field("lost")), nothing);
        let went = seat_capabilities_record(3, Some(7), 30);
        assert_eq!(names(went.field("gained")), nothing);
        assert_eq!(names(went.field("lost")), ["touch"]);
    }

    #[test]
    fn what_the_witness_asked_its_seat_for_is_a_record_with_both_times() {
        let bound = seat_device_record(
            SeatDevice::Touch,
            DeviceChange::Bind,
            "wl_seat.get_touch",
            (500, 530),
        );
        assert_eq!(bound.member, "seat_device");
        assert_eq!(
            bound.field("device").and_then(Native::as_str),
            Some("touch")
        );
        assert_eq!(
            bound.field("change").and_then(Native::as_str),
            Some("bound")
        );
        assert_eq!(
            bound.field("request").and_then(Native::as_str),
            Some("wl_seat.get_touch")
        );
        // When the seat said it, and when the request was made.
        assert_eq!(bound.stamp("observed").unwrap().value_ns, 500);
        assert_eq!(bound.stamp("requested").unwrap().value_ns, 530);

        let released = seat_device_record(
            SeatDevice::Touch,
            DeviceChange::Release,
            NO_RELEASE,
            (900, 905),
        );
        assert_eq!(
            released.field("change").and_then(Native::as_str),
            Some("released")
        );
        assert!(
            released
                .field("request")
                .and_then(Native::as_str)
                .is_some_and(|said| said.starts_with("none:"))
        );
    }

    #[test]
    fn an_input_event_keeps_the_compositors_time_and_the_instruments_apart() {
        let record = input_record(
            "key",
            3,
            vec![
                ("key".to_owned(), Native::U32(30)),
                ("state".to_owned(), pressed_or_released(1)),
            ],
            Some(4_211_000),
            9_000,
        );
        assert_eq!(record.member, "key");
        assert_eq!(record.mechanism_id, "input-witness");
        assert_eq!(record.field("event").and_then(Native::as_u64), Some(3));
        assert_eq!(record.field("key").and_then(Native::as_u64), Some(30));
        assert_eq!(
            record.field("state").and_then(Native::as_str),
            Some("pressed")
        );
        let time = record.stamp("time").unwrap();
        assert_eq!(
            (time.clock, time.value_ns),
            (ClockSource::CompositorMonotonic, 4_211_000_000_000)
        );
        let arrived = record.stamp("observed").unwrap();
        assert_eq!(
            (arrived.clock, arrived.value_ns),
            (ClockSource::InstrumentArrival, 9_000)
        );
        assert_eq!(record.instrument_arrival_ns, 9_000);
    }

    #[test]
    fn a_state_the_protocol_does_not_name_is_kept_as_its_number() {
        assert_eq!(pressed_or_released(0).as_str(), Some("released"));
        assert_eq!(pressed_or_released(7).as_u64(), Some(7));
        assert_eq!(axis_name(1).as_str(), Some("horizontal"));
        assert_eq!(axis_name(9).as_u64(), Some(9));
    }

    #[test]
    fn a_commit_is_the_instruments_and_names_the_event_it_answers() {
        let first = commit_record(0, None, 100);
        assert!(matches!(first.kind, Kind::Op { .. }));
        assert_eq!(first.stamp("requested").unwrap().value_ns, 100);
        assert!(matches!(first.field("after_event"), Some(Native::Null)));
        let answer = commit_record(4, Some(11), 200);
        assert_eq!(
            answer.field("after_event").and_then(Native::as_u64),
            Some(11)
        );
        assert_eq!(answer.field("commit").and_then(Native::as_u64), Some(4));
    }

    #[test]
    fn the_presented_time_is_on_the_clock_the_compositor_named() {
        let monotonic = presented_record(2, 5_000_000_123, Some(1), 16_666_666, 77, 0, 6_000);
        let shown = monotonic.stamp("presented").unwrap();
        assert_eq!(
            (shown.clock, shown.value_ns),
            (ClockSource::KernelMonotonic, 5_000_000_123)
        );
        assert_eq!(monotonic.stamp("observed").unwrap().value_ns, 6_000);
        assert_eq!(
            monotonic.field("refresh_ns").and_then(Native::as_u64),
            Some(16_666_666)
        );

        // Another clock, or none named, is the compositor's own.
        for clock_id in [Some(4), None] {
            let other = presented_record(2, 9, clock_id, 0, 0, 0, 1);
            assert_eq!(
                other.stamp("presented").unwrap().clock,
                ClockSource::CompositorMonotonic
            );
        }
        let unnamed = presented_record(2, 9, None, 0, 0, 0, 1);
        assert!(unnamed.field("clock_id").unwrap().why_not_read().is_some());
    }

    #[test]
    fn a_configure_names_the_states_the_protocol_names_and_marks_the_first() {
        let first = configured_record(true, (640, 360), &[4, 1, 99], 500);
        assert_eq!(first.member, "configured");
        assert!(matches!(first.field("first"), Some(Native::Bool(true))));
        assert_eq!(first.field("width").and_then(Native::as_u64), Some(640));
        assert_eq!(
            first.field("states").unwrap().to_text(),
            "[activated, maximized, 99]"
        );
        let later = configured_record(false, (800, 600), &[], 900);
        assert!(matches!(later.field("first"), Some(Native::Bool(false))));
        assert_eq!(later.field("states").unwrap().to_text(), "[]");
    }

    #[test]
    fn a_frame_of_the_animation_has_its_deadline_and_its_commit_on_one_clock() {
        let shown = Shown {
            commit: 12,
            marker: Some(12),
            requested_ns: 5_000_060,
        };
        let record = frame_record(&shown, 13, 5_000_000);
        assert_eq!(record.member, "commit");
        assert_eq!(record.mechanism_id, "animate-screen");
        assert!(matches!(record.kind, Kind::Op { .. }));
        assert_eq!(record.field("commit").and_then(Native::as_u64), Some(12));
        assert_eq!(record.field("tick").and_then(Native::as_u64), Some(13));
        assert_eq!(record.field("marker").and_then(Native::as_u64), Some(12));
        let (deadline, requested) = (
            record.stamp("deadline").unwrap(),
            record.stamp("requested").unwrap(),
        );
        assert_eq!(deadline.clock, requested.clock);
        assert_eq!(requested.value_ns - deadline.value_ns, 60);
        assert_eq!(record.instrument_arrival_ns, 5_000_060);

        // A window too small for a marker commits a frame without one.
        let bare = frame_record(
            &Shown {
                marker: None,
                ..shown
            },
            13,
            5_000_000,
        );
        assert!(matches!(bare.field("marker"), Some(Native::Null)));
    }

    #[test]
    fn a_tick_that_got_no_frame_is_a_record_with_how_late_and_why() {
        let missed = deadline_missed_record(40, 3, "woke_late", 1_000, 51_000);
        assert_eq!(missed.member, "deadline_missed");
        assert_eq!(
            missed.field("first_tick").and_then(Native::as_u64),
            Some(40)
        );
        assert_eq!(missed.field("ticks").and_then(Native::as_u64), Some(3));
        assert_eq!(
            missed.field("reason").and_then(Native::as_str),
            Some("woke_late")
        );
        assert_eq!(
            missed.field("late_by_ns").and_then(Native::as_u64),
            Some(50_000)
        );
        assert_eq!(missed.stamp("deadline").unwrap().value_ns, 1_000);
        assert_eq!(missed.stamp("observed").unwrap().value_ns, 51_000);
    }

    #[test]
    fn the_animation_is_a_driver_that_declares_its_side_effects() {
        let plan = AnimationPlan {
            output: None,
            duration: Duration::from_secs(1),
            rate: 60,
            pattern: Pattern::Marker,
            fullscreen: false,
        };
        let descriptor = animator(plan, false, Arc::default()).descriptor().clone();
        assert_eq!(descriptor.mechanism_id, "animate-screen");
        assert!(descriptor.gates.side_effects);
        assert_eq!(Pattern::default(), Pattern::Marker);
        assert_eq!(
            (Pattern::Marker.label(), Pattern::Flash.label()),
            ("marker", "flash")
        );
        // The two windows are told apart by the compositor's own words too.
        assert_ne!(WITNESS_WINDOW.app_id, ANIMATION_WINDOW.app_id);
        assert_eq!(ANIMATION_WINDOW.mechanism, ANIMATION);
    }

    #[test]
    fn a_window_asked_for_with_markers_says_who_draws_them_and_how_large() {
        let opening = Opening {
            output: None,
            identity: WITNESS_WINDOW,
            shows: Shows::Markers {
                emitter: Emitter::Witness,
                pattern: Pattern::Marker,
            },
            fullscreen: false,
            takes_input: true,
            max_events: 10,
        };
        let record = window_requested_record(opening, true);
        let markers = record.field("markers").unwrap();
        assert_eq!(
            markers.get("emitter").and_then(Native::as_str),
            Some("witness")
        );
        assert_eq!(markers.get("cell_px").and_then(Native::as_u64), Some(24));
        // A window that shows colors has no such field, as before.
        let plain = window_requested_record(
            Opening {
                shows: Shows::Colors,
                ..opening
            },
            false,
        );
        assert!(plain.field("markers").is_none());
        assert!(matches!(
            plain.field("presentation_feedback"),
            Some(Native::Bool(false))
        ));
    }

    /// What the window draws is what a capture reads: The marker written
    /// into a buffer's file, read back through the file as the capture
    /// routes read their own pools.
    #[cfg(feature = "capture")]
    #[test]
    fn the_marker_a_window_draws_is_the_marker_a_capture_reads() {
        use crate::dissect::capture::marker_read::{Geometry, Outcome, PoolReader};
        use crate::screen_marker::Reading;

        let (width, height) = DEFAULT_SIZE;
        let stride = width * 4;
        let cell_px = screen_marker::cell_px_for(DEFAULT_SIZE).unwrap();
        let mut backing = tempfile::tempfile().unwrap();
        let row = solid_row(COLORS[0], width);
        for _ in 0..height {
            backing.write_all(&row).unwrap();
        }
        let geometry = Geometry {
            width,
            height,
            stride,
            format: "Xrgb8888".to_owned(),
        };
        let mut reader = PoolReader::default();
        for (counter, emitter) in [
            (0, Emitter::Animation),
            (1, Emitter::Animation),
            (65_535, Emitter::Witness),
        ] {
            draw_marker(&backing, stride, cell_px, counter, emitter).unwrap();
            let looked = reader.look(&backing, &geometry);
            let Outcome::Read(Reading::Decoded {
                counter: read,
                emitter: by,
                place,
                confidence,
                flipped,
            }) = looked.outcome
            else {
                panic!("not decoded: {:?}", looked.outcome);
            };
            assert_eq!((read, by, flipped), (counter, emitter, false));
            assert_eq!(confidence, 1000);
            // The block sits one cell in from the window's corner.
            assert_eq!((place.x, place.y), (cell_px, cell_px));
            assert_eq!((place.width, place.height), (cell_px * 7, cell_px * 7));
        }
        // The window's own dark shade, with no marker, reads as none.
        let empty = tempfile::tempfile().unwrap();
        let mut empty_file = &empty;
        for _ in 0..height {
            empty_file.write_all(&row).unwrap();
        }
        assert_eq!(
            PoolReader::default().look(&empty, &geometry).outcome,
            Outcome::Read(Reading::NotFound)
        );
    }

    /// A capture of the window alone holds the marker at its very corner,
    /// with the quiet zone on the buffer's edge and nothing of a screen
    /// around it. It is read there at every size a window may be given and
    /// at every cell size that follows from it, on either shade.
    #[cfg(feature = "capture")]
    #[test]
    fn a_marker_at_the_corner_of_a_buffer_of_the_window_alone_is_read_at_every_size() {
        use crate::dissect::capture::marker_read::{Geometry, Outcome, PoolReader};
        use crate::screen_marker::Reading;

        let sizes = [
            (54, 54),
            (60, 400),
            (131, 97),
            (216, 216),
            (640, 360),
            (1280, 764),
            (2559, 1403),
        ];
        for (size, shade) in sizes.into_iter().flat_map(|size| COLORS.map(|c| (size, c))) {
            let (width, height) = size;
            let stride = width * 4;
            let cell_px = screen_marker::cell_px_for(size).unwrap();
            let mut backing = tempfile::tempfile().unwrap();
            let row = solid_row(shade, width);
            for _ in 0..height {
                backing.write_all(&row).unwrap();
            }
            draw_marker(&backing, stride, cell_px, 300, Emitter::Animation).unwrap();
            // The formats one compositor offers for a window, where it
            // offers neither of the two the window itself draws in.
            for format in ["Xrgb8888", "Argb8888"] {
                let geometry = Geometry {
                    width,
                    height,
                    stride,
                    format: format.to_owned(),
                };
                let looked = PoolReader::default().look(&backing, &geometry);
                assert!(
                    matches!(
                        looked.outcome,
                        Outcome::Read(Reading::Decoded {
                            counter: 300,
                            emitter: Emitter::Animation,
                            ..
                        })
                    ),
                    "{size:?} on {shade:#x} as {format}: {:?}",
                    looked.outcome
                );
            }
        }
    }

    #[test]
    fn the_note_says_what_the_seat_has_and_whether_a_touch_has_an_object_to_reach() {
        use crate::drive::injection::note_says_touch;

        let before_the_seat_said: serde_json::Value =
            serde_json::from_str(&note_text(true, None, false, 5)).unwrap();
        assert!(before_the_seat_said["seat_capabilities"].is_null());
        assert_eq!(
            note_says_touch(&note_text(true, None, false, 5)),
            Some(false)
        );

        let with_touch: serde_json::Value =
            serde_json::from_str(&note_text(false, Some(7), true, 9)).unwrap();
        assert_eq!(
            with_touch["seat_capabilities"],
            serde_json::json!(["pointer", "keyboard", "touch"])
        );
        assert_eq!(with_touch["touch_held"], true);
        assert_eq!(
            note_says_touch(&note_text(false, Some(7), true, 9)),
            Some(true)
        );
        // The seat has touch and the witness has not asked for wl_touch yet:
        // A touch sent now has no object to arrive at.
        assert_eq!(
            note_says_touch(&note_text(false, Some(7), false, 9)),
            Some(false)
        );
        assert_eq!(
            note_says_touch(&note_text(false, Some(3), false, 9)),
            Some(false)
        );
    }

    #[test]
    fn the_note_of_the_focus_is_what_an_injector_reads_and_the_wait_has_its_own_stamps() {
        use crate::drive::injection::note_says_focused;

        assert_eq!(
            note_says_focused(&note_text(true, None, false, 5)),
            Some(true)
        );
        assert_eq!(
            note_says_focused(&note_text(false, Some(7), true, 5)),
            Some(false)
        );
        let note: serde_json::Value =
            serde_json::from_str(&note_text(true, None, false, 5)).unwrap();
        assert_eq!(note["app_id"], WITNESS_WINDOW.app_id);
        assert_eq!(note["at_ns"], 5);

        let waited = focus_waited_record(100, true, Duration::from_secs(30), 2_100);
        assert_eq!(waited.member, "focus_waited");
        assert_eq!(waited.stamp("wait_started").unwrap().value_ns, 100);
        assert_eq!(waited.stamp("observed").unwrap().value_ns, 2_100);
        assert!(matches!(waited.field("arrived"), Some(Native::Bool(true))));
        assert_eq!(
            waited.field("limit_ms").and_then(Native::as_u64),
            Some(30_000)
        );
        // It is no input event, so the closed loop pairs nothing with it.
        assert!(!closed_loop::is_input_event(&waited));

        // A token is a capability: Its length is recorded, and never its text.
        let asked = activation_requested_record("XDG_ACTIVATION_TOKEN of the environment", 36, 9);
        assert_eq!(
            asked.field("token_length").and_then(Native::as_u64),
            Some(36)
        );
        assert_eq!(asked.payload.to_text().matches("token").count(), 2);
    }

    #[test]
    fn the_windows_a_bundle_never_redacts_are_the_two_this_module_opens() {
        let opened = [
            (WITNESS_WINDOW.title, WITNESS_WINDOW.app_id),
            (ANIMATION_WINDOW.title, ANIMATION_WINDOW.app_id),
        ];
        assert_eq!(crate::bundle::TOOLKIT_WINDOWS, opened);
    }

    #[test]
    fn the_witness_has_no_gate_since_it_only_opens_its_own_window() {
        let plan = Plan {
            output: None,
            duration: Duration::from_secs(1),
            fullscreen: false,
            max_events: 10,
            markers: false,
            wait_focus: None,
        };
        let descriptor = dissector_for(plan, false, Arc::default())
            .descriptor()
            .clone();
        assert_eq!(descriptor.mechanism_id, "input-witness");
        assert_eq!(descriptor.gates, Gates::NONE);
        assert_eq!(descriptor.function, "input");
    }

    #[test]
    fn a_window_is_put_on_the_output_of_the_name_given_and_no_other() {
        let names = [(61, "DP-1".to_owned()), (64, "HDMI-A-1".to_owned())];
        assert_eq!(output_named(&names, "HDMI-A-1").unwrap(), 64);
        let none = output_named(&names, "eDP-1").unwrap_err();
        assert_eq!(none.kind, crate::transport::FaultKind::NotAvailable);
        assert!(none.message.contains("`eDP-1`"), "{none}");
        assert!(none.message.contains("DP-1, HDMI-A-1"), "{none}");
        assert!(
            output_named(&[], "DP-1")
                .unwrap_err()
                .message
                .contains("none")
        );
    }

    #[test]
    fn a_window_asked_for_on_an_output_says_which_and_that_it_fills_it() {
        let opening = Opening {
            identity: ANIMATION_WINDOW,
            shows: Shows::Colors,
            output: Some("HDMI-A-1"),
            fullscreen: false,
            takes_input: false,
            max_events: usize::MAX,
        };
        let requested = window_requested_record(opening, true);
        assert_eq!(
            requested.field("output").and_then(Native::as_str),
            Some("HDMI-A-1")
        );
        assert!(matches!(
            requested.field("fullscreen"),
            Some(Native::Bool(true))
        ));
        let plain = window_requested_record(
            Opening {
                output: None,
                ..opening
            },
            true,
        );
        assert!(matches!(plain.field("output"), Some(Native::Null)));
        assert!(matches!(
            plain.field("fullscreen"),
            Some(Native::Bool(false))
        ));
    }

    #[test]
    fn a_touch_event_carries_the_compositors_id_for_its_point_and_both_stamps() {
        let mut fields = vec![("serial".to_owned(), Native::U32(4100))];
        fields.extend(touch_point(5, Some((120.5, 80.0))));
        let down = input_record("touch_down", 3, fields, Some(9_000), 9_000_400_000);
        assert_eq!(down.member, "touch_down");
        assert_eq!(down.field("event").and_then(Native::as_u64), Some(3));
        assert!(matches!(down.field("id"), Some(Native::I32(5))));
        assert!(matches!(down.field("x"), Some(Native::F64(x)) if (*x - 120.5).abs() < 1e-9));
        // The compositor's time for the event, and the instrument's arrival.
        let time = down.stamp("time").unwrap();
        assert_eq!(time.clock, ClockSource::CompositorMonotonic);
        assert_eq!(time.value_ns, 9_000_000_000);
        assert_eq!(down.stamp("observed").unwrap().value_ns, 9_000_400_000);
        // A lift names its point and has no place.
        let up = touch_point(5, None);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].0, "id");
    }
}
