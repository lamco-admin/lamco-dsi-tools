//! The `capture` commands, and which capture route they go through.
//!
//! A desktop offers screen capture in one of three ways. Two are Wayland
//! protocols that copy frames into a client's buffer, and a compositor may
//! advertise either, both or neither. The third is the `ScreenCast` portal
//! with a `PipeWire` stream, which is the only one GNOME and KDE have.
//! `capture probe` and `capture observe` read the registry, and the portal
//! when no protocol is advertised, pick the route that is there, say which
//! one they picked and why, and run that route's dissector. Nothing is tried
//! and silently replaced: When no route is there the command says so and
//! names all three.
//!
//! The portal route shows a permission dialog. It is therefore never taken on
//! the command's own initiative: It needs `--allow-dialogs`, or to be asked
//! for by name with `--route portal`.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;

use super::buffer_kind::BufferKind;
use super::drm_modifier::ModifierChoice;
use super::outputs::CapturePlan;
use super::pipewire_stream::{HoldCount, HoldPlan};
use super::pixel_formats::PixelFormats;
use super::portal_screencast::{self, CastArgs};
use super::{ext_image_copy, wlr_screencopy};
use crate::capture::CaptureSink;
use crate::cli::Bounds;
use crate::cli::{DialogArgs, PersistArgs};
use crate::dissect::protocols::portal;
use crate::dissector::{self, Dissector};
use crate::lens::frame_timing::{self, EXT_IMAGE_COPY, FrameProtocol, WLR_SCREENCOPY};
use crate::lens::{cast_timing, glass, intervals, machine_cost};
use crate::record::Record;
use crate::soak::SoakArgs;
use crate::transport::dbus::{self, Bus};
use crate::transport::host;
use crate::transport::wayland::{self, Global};
use crate::transport::{Fault, FaultKind};

/// The globals ext-image-copy-capture needs to capture an output.
const EXT_GLOBALS: [&str; 2] = [
    "ext_image_copy_capture_manager_v1",
    "ext_output_image_capture_source_manager_v1",
];
const WLR_GLOBAL: &str = "zwlr_screencopy_manager_v1";

/// The portal route's name, for a person.
const PORTAL_ROUTE: &str = "ScreenCast portal and PipeWire";
const SCREEN_CAST_INTERFACE: &str = "org.freedesktop.portal.ScreenCast";

/// Which route a command is to use.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RouteChoice {
    /// The route that is there: A Wayland capture protocol the compositor advertises, or the portal with --allow-dialogs
    #[default]
    Auto,
    /// ext-image-copy-capture-v1
    ExtImageCopy,
    /// wlr-screencopy
    WlrScreencopy,
    /// The portal's screen cast and its stream, which shows a permission dialog
    Portal,
}

/// What the capture commands share beyond their own limits.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a flag of the command line, and a flag is there or it is not"
)]
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct RouteArgs {
    /// The capture route to use
    #[arg(long, value_enum, default_value_t)]
    pub route: RouteChoice,

    /// Let --route auto take the portal route, which shows a permission dialog
    #[arg(long)]
    pub allow_dialogs: bool,

    #[command(flatten)]
    pub dialog: DialogArgs,

    #[command(flatten)]
    pub cast: CastArgs,

    #[command(flatten)]
    pub persist: PersistArgs,

    /// ext-image-copy-capture: Capture a window in the place of an output, the one whose app id, title or identifier this is; with no value, the window of `dsido screen animate`
    #[arg(
        long,
        value_name = "APP-ID|TITLE|IDENTIFIER",
        num_args = 0..=1,
        default_missing_value = ANIMATION_APP_ID
    )]
    pub window: Option<String>,

    /// ext-image-copy-capture: Also capture the cursor's own session over the source, which gives where the cursor is, its hotspot, when it enters and leaves, and the frames of its image
    #[arg(long)]
    pub cursor: bool,

    /// Read each buffer's pixels and look for a screen marker; its counter, place and a confidence are stored, or figures of what its rows held, and no pixel
    #[arg(long)]
    pub read_markers: bool,

    /// Portal route: Ask for memory buffers and no DMA-BUF, which are the buffers --read-markers can read
    #[arg(long)]
    pub memory_buffers: bool,

    /// Portal route: The DRM format modifiers to offer with the DMA-BUF formats, which is auto (the implicit and the linear one), linear, all (every one the stream's node lists, read again once if it lists none, and said when it still lists none), or a list such as 0x100000000000009,0
    #[arg(long, default_value = "auto", value_name = "auto|linear|all|LIST")]
    pub modifiers: ModifierChoice,

    /// Portal route: The pixel formats the stream accepts, by SPA's names and the one preferred first, as `RGBx,BGRx`. Each is offered as a DMA-BUF format and again as a memory format, in this order, and a producer that picks the consumer's first of the formats both name then picks the first of these (default: `BGRx,BGRA,RGBx,RGBA`, the order before there was a choice). Of the eight 8-bit RGB formats: `RGBx, BGRx, xRGB, xBGR, RGBA, BGRA, ARGB, ABGR`
    #[arg(long, default_value = "BGRx,BGRA,RGBx,RGBA", value_name = "LIST")]
    pub pixel_formats: PixelFormats,

    /// Portal route: Keep the first this many buffers the stream gives, or `all` of them, and give none of them back until --hold-for has gone by from the first. A consumer that holds every buffer of its sender's pool, then lets them go, is what shows a sender that stops sending when none comes back. In this mode the instrument leaks one `PipeWire` stream object per run: The crate forbids unsafe code, and the library's buffer guard gives the buffer back when it is dropped, so a buffer can be kept past the event that dequeued it only by keeping the stream it borrows for good (nothing else is leaked, and the stream is disconnected at the end). Not with --soak
    #[arg(long, value_name = "N|all")]
    pub hold_buffers: Option<HoldCount>,

    /// With --hold-buffers: How long the held buffers are kept, counted from the first (as 500ms, 2s or 1m; default: 2s). Give --duration and --frames room beyond it: The read lasts until the buffers are given back
    #[arg(long, value_name = "DURATION", value_parser = crate::timing::parse_span, requires = "hold_buffers")]
    pub hold_for: Option<Duration>,

    /// With --read-markers: Map no DMA-BUF, neither in the instrument's helper on the portal route nor through libgbm with --buffers dmabuf. On the portal route a DMA-BUF is then read only where the stream's client library mapped it, and with --buffers dmabuf none is read
    #[arg(long)]
    pub no_dmabuf_map: bool,

    /// ext-image-copy-capture: The kind of buffer the instrument makes for the frames, shm or dmabuf. dmabuf allocates through libgbm on the render node the session names and needs the dmabuf build feature; wlr-screencopy and the portal route are not changed by it
    #[arg(long, value_enum, default_value_t, value_name = "KIND")]
    pub buffers: BufferKind,
}

/// The app id of the window `dsido screen animate` opens, which is the window
/// `--window` captures when it names none: The marker in each of its frames
/// is then read back from a capture of the window alone. The window's own
/// module is in a build with the `input` feature, so the name is written
/// here too, and a test holds the two to each other.
pub(crate) const ANIMATION_APP_ID: &str = "dsido-screen-animate";

/// Arguments for the capture observe subcommand.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct CaptureObserveArgs {
    /// Maximum duration to observe (seconds).
    #[arg(short, long, default_value = "2")]
    pub duration: u64,

    /// Name of the output to capture, as `wl_output` names it (default: the first output).
    #[arg(short, long)]
    pub output: Option<String>,

    /// Stop after this many frames (default: 5, and no limit with --soak).
    #[arg(short, long)]
    pub frames: Option<u64>,

    #[command(flatten)]
    pub route: RouteArgs,

    #[command(flatten)]
    pub soak: SoakArgs,

    /// Before the capture, hold still for this many seconds with nothing capturing, and read the compositor's processor time at both ends of the wait: The report then gives the compositor's milliseconds for each captured frame, beside what it spends unasked over the same time (a quiet reference window; not with --soak)
    #[arg(long, value_name = "SECONDS")]
    pub quiet_reference: Option<u64>,

    /// End the capture when a file appears at this path, which is how it is ended together with what it runs beside: `dsido screen animate ...; touch <path>`
    #[arg(long, value_name = "PATH")]
    pub until_file: Option<std::path::PathBuf>,
}

/// How often the path named with `--until-file` is looked at. It bounds how
/// long the capture goes on after the file appeared.
const UNTIL_FILE_RECHECK: Duration = Duration::from_millis(50);

/// The watch of the path named with `--until-file`: A thread that looks
/// whether something is there and ends the requested window when it is. It
/// is a thread and no task, since a capture's loop may hold the runtime's
/// thread. It stops when this is dropped.
struct UntilFile {
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl UntilFile {
    /// Begin the watch. A file that is there already would end the run at
    /// once, which nobody asks for, so it is refused.
    fn watch(
        path: &std::path::Path,
        window: &Arc<crate::cli::RequestedWindow>,
    ) -> Result<Self, Fault> {
        if host::is_there(path) {
            return Err(Fault::failed(format!(
                "--until-file {} names something that is there already, so the capture would \
                 end at once: Remove it, or name another path",
                path.display()
            )));
        }
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (path, window, stopped) = (path.to_owned(), Arc::clone(window), Arc::clone(&stop));
        std::thread::spawn(move || {
            use std::sync::atomic::Ordering;
            while !stopped.load(Ordering::Relaxed) && !window.is_cut() {
                if host::is_there(&path) {
                    window.cut_short(crate::capture::CutShortBy::UntilFile);
                    return;
                }
                std::thread::sleep(UNTIL_FILE_RECHECK);
            }
        });
        Ok(Self { stop })
    }
}

impl Drop for UntilFile {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The number of frames `capture observe` stops at when its line names none
/// and it is not a long run, which keeps the records readable.
const DEFAULT_FRAMES: u64 = 5;

/// Arguments for the capture probe subcommand.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct CaptureProbeArgs {
    /// Duration to capture frames (seconds)
    #[arg(short, long, default_value = "10")]
    pub duration: u64,

    /// Name of the output to capture, as `wl_output` names it (default: the first output)
    #[arg(short, long)]
    pub output: Option<String>,

    #[command(flatten)]
    pub route: RouteArgs,
}

/// A way to capture the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// A Wayland protocol that copies frames on request.
    Protocol(FrameProtocol),
    /// A portal session and the stream it hands out.
    Portal,
}

impl Way {
    fn name(self) -> &'static str {
        match self {
            Self::Protocol(protocol) => protocol.name,
            Self::Portal => PORTAL_ROUTE,
        }
    }

    fn mechanism_id(self) -> &'static str {
        match self {
            Self::Protocol(protocol) => protocol.mechanism_id,
            Self::Portal => portal_screencast::MECHANISM_ID,
        }
    }
}

/// The route a command goes through, and why that one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Route {
    way: Way,
    why: String,
}

/// What is known about the portal's `ScreenCast` interface when a route is
/// picked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PortalOffer {
    /// The portal exports the interface.
    Offered,
    NotOffered,
    /// It could not be found out, with why.
    Unknown(String),
    /// A Wayland protocol was there, so the portal was not asked.
    NotAsked,
}

/// What the session offers, as far as picking a route needs it.
struct Offered<'a> {
    globals: &'a [Global],
    /// Why there are no globals to read, when the registry could not be.
    no_registry: Option<&'a str>,
    portal: PortalOffer,
}

/// What `--route auto` says when it will not take the portal route itself.
fn portal_needs_consent(no_protocol: &str) -> Fault {
    Fault::not_available(format!(
        "{no_protocol}. The portal exports ScreenCast, which is the capture route here, and it \
         shows a permission dialog: Pass --allow-dialogs to let this command open it, or name \
         the route with --route portal"
    ))
}

/// Pick the route from what the session offers.
///
/// With no preference, ext-image-copy-capture is taken when its two globals
/// are there, since it is the protocol the other is being replaced by, then
/// wlr-screencopy, then the portal when it exports `ScreenCast` and dialogs
/// were allowed. A route that was asked for by name is used whether or not it
/// is offered: Its dissector then reports what is missing, which is the
/// answer to the question that was asked.
fn choose_route(
    offered: &Offered<'_>,
    choice: RouteChoice,
    allow_dialogs: bool,
) -> Result<Route, Fault> {
    let advertised = |interface: &str| offered.globals.iter().any(|g| g.interface == interface);
    let ext = EXT_GLOBALS.iter().all(|interface| advertised(interface));
    let wlr = advertised(WLR_GLOBAL);
    let asked = |way: Way| Route {
        way,
        why: "it was asked for with --route".to_owned(),
    };
    let no_protocol = offered.no_registry.map_or_else(
        || {
            format!(
                "the compositor advertises no capture protocol: Neither {} with {}, nor \
                 {WLR_GLOBAL}",
                EXT_GLOBALS[0], EXT_GLOBALS[1]
            )
        },
        |why| format!("no Wayland capture protocol can be used ({why})"),
    );
    match choice {
        RouteChoice::ExtImageCopy => Ok(asked(Way::Protocol(EXT_IMAGE_COPY))),
        RouteChoice::WlrScreencopy => Ok(asked(Way::Protocol(WLR_SCREENCOPY))),
        RouteChoice::Portal => Ok(asked(Way::Portal)),
        RouteChoice::Auto if ext => Ok(Route {
            way: Way::Protocol(EXT_IMAGE_COPY),
            why: if wlr {
                format!(
                    "the compositor advertises it; it advertises {WLR_GLOBAL} too, which --route \
                     wlr-screencopy selects"
                )
            } else {
                "the compositor advertises it, and no wlr-screencopy".to_owned()
            },
        }),
        RouteChoice::Auto if wlr => Ok(Route {
            way: Way::Protocol(WLR_SCREENCOPY),
            why: format!(
                "the compositor advertises {WLR_GLOBAL}, and not the two globals \
                 ext-image-copy-capture needs ({})",
                EXT_GLOBALS.join(", ")
            ),
        }),
        RouteChoice::Auto => match &offered.portal {
            PortalOffer::Offered if allow_dialogs => Ok(Route {
                way: Way::Portal,
                why: format!(
                    "{no_protocol}, and the portal exports ScreenCast; its permission dialog was \
                     allowed with --allow-dialogs"
                ),
            }),
            PortalOffer::Offered => Err(portal_needs_consent(&no_protocol)),
            PortalOffer::NotOffered => Err(Fault::not_available(format!(
                "{no_protocol}, and the portal exports no ScreenCast interface. GNOME and KDE \
                 capture through the ScreenCast portal and PipeWire"
            ))),
            PortalOffer::Unknown(why) => Err(Fault::not_available(format!(
                "{no_protocol}, and whether the portal exports ScreenCast could not be read: \
                 {why}. GNOME and KDE capture through the ScreenCast portal and PipeWire"
            ))),
            PortalOffer::NotAsked => Err(Fault::failed(
                "no capture protocol is advertised and the portal was not asked".to_owned(),
            )),
        },
    }
}

/// Whether the portal exports `ScreenCast`, from the interfaces its object
/// lists. No session is created, so no dialog appears.
///
/// A portal that is not running is not asked: Calling it would have D-Bus
/// start it, and these commands start nothing on their own. It is reported as
/// unknown, with how to find out.
async fn read_portal_offer() -> Result<PortalOffer, Fault> {
    let conn = dbus::connect(Bus::Session).await?;
    if dbus::name_owner(&conn, portal::PORTAL_NAME)
        .await?
        .is_none()
    {
        return Ok(PortalOffer::Unknown(
            "the portal is not running. It is started on demand, and this command does not \
             start it; `dsisee portal diagnose --wake-portal` does"
                .to_owned(),
        ));
    }
    let xml = dbus::introspection_xml(&conn, portal::PORTAL_NAME, portal::PORTAL_PATH).await?;
    Ok(offer_among(&portal::exported_interfaces(&xml)))
}

fn offer_among(interfaces: &[String]) -> PortalOffer {
    if interfaces
        .iter()
        .any(|exported| exported == SCREEN_CAST_INTERFACE)
    {
        PortalOffer::Offered
    } else {
        PortalOffer::NotOffered
    }
}

/// Whether a set of globals holds a capture protocol this command can use.
fn has_capture_protocol(globals: &[Global]) -> bool {
    let advertised = |interface: &str| globals.iter().any(|g| g.interface == interface);
    EXT_GLOBALS.iter().all(|interface| advertised(interface)) || advertised(WLR_GLOBAL)
}

/// Read what the session offers and pick the route. The registry read blocks
/// on the display socket, so it runs on a blocking task. The portal is asked
/// only when no Wayland protocol is there.
async fn route_for(args: &RouteArgs) -> Result<Route, Fault> {
    // A route asked for by name needs no look at the session.
    if args.route != RouteChoice::Auto {
        let nothing = Offered {
            globals: &[],
            no_registry: None,
            portal: PortalOffer::NotAsked,
        };
        return choose_route(&nothing, args.route, args.allow_dialogs);
    }
    let read = tokio::task::spawn_blocking(wayland::enumerate_globals)
        .await
        .map_err(|e| Fault::failed(format!("the registry task did not finish: {e}")))?;
    // A session with no Wayland display has no Wayland protocol, and may
    // still have the portal. Any other failure of the registry is the
    // command's failure.
    let (globals, no_registry) = match read {
        Ok(globals) => (globals, None),
        Err(fault) if fault.kind == FaultKind::NotAvailable => (Vec::new(), Some(fault.message)),
        Err(fault) => return Err(fault),
    };
    let portal = if has_capture_protocol(&globals) {
        PortalOffer::NotAsked
    } else {
        read_portal_offer()
            .await
            .unwrap_or_else(|fault| PortalOffer::Unknown(fault.message))
    };
    let offered = Offered {
        globals: &globals,
        no_registry: no_registry.as_deref(),
        portal,
    };
    choose_route(&offered, args.route, args.allow_dialogs)
}

/// How long held buffers are kept when `--hold-for` does not say.
const DEFAULT_HOLD: Duration = Duration::from_secs(2);

impl RouteArgs {
    /// What `--hold-buffers` and `--hold-for` ask for, when they ask.
    pub(crate) fn hold_plan(&self) -> Option<HoldPlan> {
        self.hold_buffers.map(|count| HoldPlan {
            count: match count {
                HoldCount::Some(count) => Some(count),
                HoldCount::All => None,
            },
            for_: self.hold_for.unwrap_or(DEFAULT_HOLD),
        })
    }
}

/// The pixel formats are offered when a screen cast's stream is negotiated,
/// which a Wayland capture protocol has none of.
fn refuse_portal_only_flags(route: &Route, args: &RouteArgs) -> Result<(), Fault> {
    if !args.pixel_formats.is_default() && route.way != Way::Portal {
        return Err(Fault::failed(format!(
            "--pixel-formats does not apply to {}: The pixel formats a consumer accepts are \
             offered when the format of a screen cast's stream is negotiated, which is the \
             portal route's",
            route.way.name()
        )));
    }
    if args.hold_buffers.is_some() && route.way != Way::Portal {
        return Err(Fault::failed(format!(
            "--hold-buffers does not apply to {}: The instrument holds buffers of a screen cast's \
             stream, which is the portal route's; the frames of a Wayland capture protocol are \
             copied into buffers it made itself",
            route.way.name()
        )));
    }
    Ok(())
}

/// The dissector of a route. `plan` is for the Wayland protocols; the portal
/// route takes what to ask the portal for, and how long to wait for a person.
fn dissector_of(
    route: &Route,
    plan: CapturePlan,
    args: &RouteArgs,
    bounds: &Bounds,
    json: bool,
) -> Result<Box<dyn Dissector>, Fault> {
    // The buffers of a Wayland capture protocol are the instrument's own
    // memory already, so the flag would be quietly ignored there.
    if args.memory_buffers && route.way != Way::Portal {
        return Err(Fault::failed(format!(
            "--memory-buffers does not apply to {}: The frames of a Wayland capture protocol are \
             copied into shared memory the instrument made, which --read-markers reads as it is",
            route.way.name()
        )));
    }
    // Modifiers are a matter of the stream's format negotiation, which a
    // Wayland capture protocol has none of, and a consumer of memory only
    // offers no DMA-BUF format to put one on.
    if args.modifiers != ModifierChoice::Auto {
        if route.way != Way::Portal {
            return Err(Fault::failed(format!(
                "--modifiers does not apply to {}: A modifier is offered when the format of a \
                 screen cast's stream is negotiated, which is the portal route's",
                route.way.name()
            )));
        }
        if args.memory_buffers {
            return Err(Fault::failed(
                "--modifiers does not go with --memory-buffers: A consumer of memory buffers \
                 offers no DMA-BUF format, so it has no modifier to offer",
            ));
        }
    }
    refuse_portal_only_flags(route, args)?;
    // A DMA-BUF client buffer is made on ext-image-copy-capture only. The
    // other protocol is left on shared memory, and a screen cast's buffers
    // are the producer's, so the option would be quietly ignored there.
    let ext_dmabuf = args.buffers == BufferKind::Dmabuf;
    if ext_dmabuf {
        if route.way != Way::Protocol(EXT_IMAGE_COPY) {
            return Err(Fault::failed(format!(
                "--buffers dmabuf applies to ext-image-copy-capture-v1 only, and the capture route \
                 is {} ({}): wlr-screencopy is left on shared memory, and the buffers of a screen \
                 cast are its producer's",
                route.way.name(),
                route.why
            )));
        }
        #[cfg(not(feature = "dmabuf"))]
        return Err(Fault::not_available(super::buffer_kind::NO_GBM));
    }
    // The helper maps a DMA-BUF of a screen cast's stream, or one the
    // instrument made, when its pixels are read. Anywhere else the flag
    // would turn off nothing.
    if args.no_dmabuf_map {
        if route.way != Way::Portal && !ext_dmabuf {
            return Err(Fault::failed(format!(
                "--no-dmabuf-map does not apply to {}: The frames of a Wayland capture protocol \
                 are in shared memory the instrument made, and no DMA-BUF is mapped for them, \
                 unless --buffers dmabuf makes one on ext-image-copy-capture",
                route.way.name()
            )));
        }
        if !args.read_markers {
            return Err(Fault::failed(
                "--no-dmabuf-map goes with --read-markers: Without it no buffer's pixels are \
                 read, so nothing is mapped that the flag could turn off",
            ));
        }
        if args.memory_buffers {
            return Err(Fault::failed(
                "--no-dmabuf-map does not go with --memory-buffers: A consumer of memory buffers \
                 is offered no DMA-BUF to map",
            ));
        }
    }
    // A window and a cursor session are sources of ext-image-copy-capture.
    // The other protocol captures outputs only, and the portal's window is
    // chosen by a person in its dialog.
    if (args.window.is_some() || args.cursor) && route.way != Way::Protocol(EXT_IMAGE_COPY) {
        return Err(Fault::not_available(format!(
            "--window and --cursor are sources of ext-image-copy-capture-v1, and the capture \
             route is {} ({}). wlr-screencopy captures outputs only; through the portal a window \
             is asked for with --source-types window and the cursor with --cursor-mode metadata",
            route.way.name(),
            route.why
        )));
    }
    // A capture has one source, and naming two would have one quietly win.
    if let (Some(output), Some(window)) = (&plan.output, &args.window) {
        return Err(Fault::failed(format!(
            "--output {output} and --window {window} each name what is captured: Give one"
        )));
    }
    // A portal session's kind and its restore token mean nothing to a
    // Wayland capture protocol, and would be quietly ignored there too.
    if route.way != Way::Portal && (args.persist.given() || args.cast.names_a_session()) {
        return Err(Fault::failed(format!(
            "--persist, --restore-token and --session apply to the portal route only, and the route is {}: A Wayland capture protocol opens no portal session",
            route.way.name()
        )));
    }
    match route.way {
        Way::Protocol(protocol) if protocol == WLR_SCREENCOPY => {
            Ok(wlr_screencopy::dissector_for(plan))
        }
        Way::Protocol(_) => Ok(ext_image_copy::dissector_for(plan)),
        Way::Portal => {
            // The source is chosen by the person who answers the dialog, so
            // an output named here would be quietly ignored.
            if let Some(output) = &plan.output {
                return Err(Fault::failed(format!(
                    "--output {output} does not apply to the portal route: The person who \
                     answers the dialog chooses what is shared"
                )));
            }
            Ok(portal_screencast::dissector_for(
                args.cast.request(),
                args.persist.persistence_or_exit(),
                args.dialog.wait(&bounds.person, json),
                plan,
            ))
        }
    }
}

/// What the commands add to the capture about the choice they made.
#[derive(Debug, serde::Serialize)]
struct RouteTaken {
    protocol: &'static str,
    mechanism_id: &'static str,
    chosen_because: String,
}

impl RouteTaken {
    fn of(route: &Route) -> Self {
        Self {
            protocol: route.way.name(),
            mechanism_id: route.way.mechanism_id(),
            chosen_because: route.why.clone(),
        }
    }
}

#[derive(Debug, serde::Serialize)]
struct ObserveSummary {
    route: RouteTaken,
    /// The toplevels the compositor listed, when a window was asked for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    windows_listed: Vec<frame_timing::ToplevelListed>,
    /// The window that was captured, and the cursor's own session, when
    /// either was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<frame_timing::WindowCaptured>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<Box<frame_timing::CursorSeen>>,
    /// What reading the buffers' pixels came to. Absent without
    /// `--read-markers`.
    #[serde(skip_serializing_if = "Option::is_none")]
    markers: Option<glass::ReadAccount>,
    /// The portal route's negotiated format and its buffers' layout, as
    /// flat fields. Absent on the other routes and when no format was
    /// chosen and no buffer came.
    #[serde(skip_serializing_if = "Option::is_none")]
    negotiation: Option<cast_timing::Negotiation>,
    /// What the compositor spent for each captured frame, against the quiet
    /// window taken first. Present with `--quiet-reference`.
    #[serde(skip_serializing_if = "Option::is_none")]
    compositor_cost: Option<machine_cost::FrameCost>,
}

#[derive(Debug, serde::Serialize)]
struct ProbeSummary<Timing: serde::Serialize> {
    route: RouteTaken,
    #[serde(skip_serializing_if = "Option::is_none")]
    markers: Option<glass::ReadAccount>,
    #[serde(flatten)]
    timing: Timing,
}

/// What reading the buffers' pixels came to, when it was asked for.
fn markers_read(route: &Route, args: &RouteArgs, records: &[Record]) -> Option<glass::ReadAccount> {
    args.read_markers
        .then(|| glass::read_account(records, route.way.mechanism_id()))
}

/// The lines a command prints about the pixels it read.
pub(crate) fn print_markers(read: Option<&glass::ReadAccount>) {
    let Some(read) = read else {
        return;
    };
    println!(
        "\nMarkers: {} buffer(s) searched; decoded {}, found and not decodable {}, no marker \
         found {}, not read {}. No pixel is stored.",
        read.buffers, read.decoded, read.not_decodable, read.not_found, read.not_read
    );
    for (path, count) in &read.read_paths {
        println!("  Read path, {count} buffer(s): {path}");
    }
    for (reason, count) in &read.not_read_reasons {
        println!("  Not read, {count} buffer(s): {reason}");
    }
    if let Some(line) = read.rows_held.as_ref().and_then(glass::HeldAccount::line) {
        println!("  {line}");
    }
}

fn print_route(route: &Route) {
    println!("Capture route: {} ({})\n", route.way.name(), route.why);
}

/// `capture observe`: run a capture and emit its records.
pub(crate) async fn run(
    tool: &'static str,
    args: &CaptureObserveArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let stream = args.soak.plan(sink, "capture observe")?;
    if stream.is_some() && args.route.hold_buffers.is_some() {
        return Err(Fault::failed(
            "--hold-buffers does not go with --soak: A long run keeps nothing in memory, and held \
             buffers are the producer's pool kept for a time",
        )
        .into());
    }
    if stream.is_some() && args.quiet_reference.is_some() {
        return Err(Fault::failed(
            "--quiet-reference does not go with --soak: A long run is written as a stream while \
             it goes, and the quiet window is a reading taken before one capture",
        )
        .into());
    }
    let route = route_for(&args.route).await?;
    if !sink.json {
        println!("=== Screen capture, recorded ===");
        print_route(&route);
        if route.way == Way::Portal && !portal_screencast::READS_STREAM {
            println!(
                "The portal session is opened and recorded. The stream is not read: {}.\n",
                portal_screencast::no_stream_reason()
            );
        }
    }
    let plan = CapturePlan {
        duration: stream
            .as_ref()
            .map_or(Duration::from_secs(args.duration), |long| long.duration),
        window: Arc::clone(&bounds.window),
        output: args.output.clone(),
        every_output: false,
        capture_window: args.route.window.clone(),
        capture_cursor: args.route.cursor,
        // A long run is ended by its time and not by a count of frames,
        // unless the line names one.
        frame_limit: args
            .frames
            .or_else(|| stream.is_none().then_some(DEFAULT_FRAMES)),
        read_markers: args.route.read_markers,
        memory_buffers: args.route.memory_buffers,
        modifiers: args.route.modifiers.clone(),
        pixel_formats: args.route.pixel_formats.clone(),
        hold: args.route.hold_plan(),
        dmabuf_map: !args.route.no_dmabuf_map,
        buffers: args.route.buffers,
    };
    let mut dissector = dissector_of(&route, plan, &args.route, bounds, sink.json)?;
    let _until_file = args
        .until_file
        .as_deref()
        .map(|path| UntilFile::watch(path, &bounds.window))
        .transpose()?;
    let budget = bounds.working_time();
    if let Some(stream) = &stream {
        return dissector::stream_within(tool, dissector.as_mut(), &budget, stream)
            .await?
            .finish(sink.json);
    }
    let taken = dissector::capture_within_after(
        tool,
        dissector.as_mut(),
        &budget,
        args.quiet_reference.map(Duration::from_secs),
    )
    .await
    .or_fault()?;
    let capture = &taken.capture;

    let of_source = frame_timing::summarize(&capture.records, &EXT_IMAGE_COPY);
    let cast = (route.way == Way::Portal).then(|| cast_timing::summarize(&capture.records));
    let summary = ObserveSummary {
        route: RouteTaken::of(&route),
        windows_listed: frame_timing::toplevels_listed(&capture.records),
        window: of_source.window,
        cursor: of_source.cursor,
        markers: markers_read(&route, &args.route, &capture.records),
        negotiation: cast.as_ref().and_then(|timing| timing.negotiation.clone()),
        compositor_cost: machine_cost::per_frame(&capture.records),
    };
    if sink.emit(&capture.with_summary(&summary))? {
        return taken.verdict();
    }
    if let Some(timing) = cast {
        print!("{}", portal_screencast::session_text(&capture.records));
        if timing.buffers > 0 {
            println!();
            cast_timing::print(&timing);
        }
    } else {
        print_summary(&capture.records);
    }
    print_markers(summary.markers.as_ref());
    if let Some(cost) = &summary.compositor_cost {
        print!("\n{}", cost.to_text());
    }
    if let Some(note) = taken.cut_short_note() {
        eprintln!("{note}");
    }
    taken.verdict()
}

/// `capture probe`: capture for the whole duration, then summarize the frame
/// timing from the records. With no frame there is nothing to summarize and
/// the command fails, since timing frames is what it was asked to do.
pub(crate) async fn run_probe(
    tool: &'static str,
    args: &CaptureProbeArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let route = route_for(&args.route).await?;
    // Timing frames is this command's whole job. Where the stream cannot be
    // read, that is said before a person is asked to answer a dialog for it.
    if route.way == Way::Portal && !portal_screencast::READS_STREAM {
        return Err(Fault::not_available(format!(
            "the capture route is the {PORTAL_ROUTE} ({}), and its frames cannot be timed here: \
             {}. `capture observe --route portal` opens the portal session and records it",
            route.why,
            portal_screencast::no_stream_reason()
        ))
        .into());
    }
    if !sink.json {
        println!("=== Screen capture frame timing ===");
        print_route(&route);
        println!("Capturing for {} seconds.\n", args.duration);
    }
    let plan = CapturePlan {
        duration: Duration::from_secs(args.duration),
        window: Arc::clone(&bounds.window),
        output: args.output.clone(),
        every_output: false,
        capture_window: args.route.window.clone(),
        capture_cursor: args.route.cursor,
        frame_limit: None,
        read_markers: args.route.read_markers,
        memory_buffers: args.route.memory_buffers,
        modifiers: args.route.modifiers.clone(),
        pixel_formats: args.route.pixel_formats.clone(),
        hold: args.route.hold_plan(),
        dmabuf_map: !args.route.no_dmabuf_map,
        buffers: args.route.buffers,
    };
    let mut dissector = dissector_of(&route, plan, &args.route, bounds, sink.json)?;
    let budget = bounds.working_time();
    let taken = dissector::capture_within(tool, dissector.as_mut(), &budget)
        .await
        .or_fault()?;
    let capture = &taken.capture;
    let note = taken.cut_short_note().filter(|_| !sink.json);

    let Way::Protocol(protocol) = route.way else {
        let timing = cast_timing::summarize(&capture.records);
        if timing.buffers == 0 && taken.complete() {
            return Err(Fault::failed(format!(
                "no buffer arrived in {} seconds through the {PORTAL_ROUTE}",
                args.duration
            ))
            .into());
        }
        let summary = ProbeSummary {
            route: RouteTaken::of(&route),
            markers: markers_read(&route, &args.route, &capture.records),
            timing,
        };
        if !sink.emit(&capture.with_summary(&summary))? {
            print!("{}", portal_screencast::session_text(&capture.records));
            println!();
            cast_timing::print(&summary.timing);
            print_markers(summary.markers.as_ref());
        }
        if let Some(note) = note {
            eprintln!("{note}");
        }
        return taken.verdict();
    };

    let timing = frame_timing::summarize(&capture.records, &protocol);
    if timing.frames_ready == 0 && taken.complete() {
        return Err(Fault::failed(format!(
            "no frame became ready in {} seconds through {} ({} failed, {} requested)",
            args.duration, protocol.name, timing.frames_failed, timing.frames_requested
        ))
        .into());
    }

    let summary = ProbeSummary {
        route: RouteTaken::of(&route),
        markers: markers_read(&route, &args.route, &capture.records),
        timing,
    };
    if !sink.emit(&capture.with_summary(&summary))? {
        print_probe(&summary.timing);
        print_markers(summary.markers.as_ref());
    }
    if let Some(note) = note {
        eprintln!("{note}");
    }
    taken.verdict()
}

/// What was captured: An output by its name, or a window by the names its
/// toplevel gave.
fn source_line(timing: &frame_timing::FrameTiming) -> String {
    let Some(window) = &timing.window else {
        return format!(
            "Output: {} (wl_output global {})",
            timing.output_name.as_deref().unwrap_or("(sent no name)"),
            timing
                .output_global
                .map_or_else(|| "?".to_owned(), |g| g.to_string())
        );
    };
    let or_none = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
    format!(
        "Window: app id `{}`, title `{}`, identifier `{}` (asked for `{}`; {} toplevel(s) listed)",
        or_none(&window.app_id),
        or_none(&window.title),
        or_none(&window.identifier),
        or_none(&window.asked_for),
        window.toplevels_listed
    )
}

/// What the cursor's own session delivered, for the commands' text.
pub(crate) fn cursor_text(cursor: &frame_timing::CursorSeen) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if let Some(why) = &cursor.not_opened_because {
        let _ = writeln!(out, "Cursor session: Not opened ({why})");
        return out;
    }
    let _ = writeln!(
        out,
        "Cursor session: {} enter, {} leave, {} position and {} hotspot event(s){}",
        cursor.enters,
        cursor.leaves,
        cursor.positions,
        cursor.hotspots,
        cursor
            .last_hotspot
            .map_or_else(String::new, |(x, y)| format!(
                "; the hotspot last given is {x},{y}"
            ))
    );
    if let Some(d) = &cursor.position_interval.distribution {
        let _ = writeln!(
            out,
            "  Between position events ({} intervals): Median {:.3} ms, p95 {:.3} ms, max {:.3} ms",
            d.count,
            d.median_ns as f64 / 1e6,
            d.p95_ns as f64 / 1e6,
            d.max_ns as f64 / 1e6
        );
    }
    let frames = &cursor.frames;
    let _ = writeln!(
        out,
        "  Frames of the cursor's image: {} requested, {} ready, {} failed{}",
        frames.frames_requested,
        frames.frames_ready,
        frames.frames_failed,
        frames
            .buffer
            .as_ref()
            .map_or_else(String::new, |buffer| format!(
                ", into a buffer of {}x{} {}",
                buffer.width, buffer.height, buffer.format
            ))
    );
    if let Some(d) = &frames.request_to_ready {
        let _ = writeln!(
            out,
            "  Request to ready event ({} frames): Median {:.3} ms, max {:.3} ms.",
            d.count,
            d.median_ns as f64 / 1e6,
            d.max_ns as f64 / 1e6
        );
    }
    if let Some(rate) = cursor.frames_answered_per_second {
        let _ = writeln!(
            out,
            "  Frames that became ready: {rate:.1} a second, from the first request to the last \
             ready event."
        );
    }
    if frames.frames_ready > 0 {
        let images = &cursor.images;
        let _ = writeln!(
            out,
            "  Images, by a hash of each frame's bytes (no pixel is kept): {} hashed, {} not; {} \
             held the same bytes as the frame before and {} did not.",
            images.hashed, images.not_hashed, images.same_as_before, images.differing_from_before
        );
        let _ = writeln!(out, "  {}.", cursor.frames_fit.request_to_ready_is());
    }
    if let Some(why) = &cursor.frames_not_requested_because {
        let _ = writeln!(out, "  Frames were not asked for at some point: {why}");
    }
    out
}

fn print_probe(timing: &frame_timing::FrameTiming) {
    println!("{}", source_line(timing));
    if let Some(buffer) = &timing.buffer {
        println!(
            "Buffer: {}x{} {}{}{}",
            buffer.width,
            buffer.height,
            buffer.format,
            buffer
                .kind
                .as_ref()
                .map_or_else(String::new, |kind| format!(
                    ", of the kind {kind}, which the instrument made"
                )),
            buffer.modifier.map_or_else(String::new, |modifier| format!(
                ", modifier {}",
                super::drm_modifier::in_words(modifier)
            ))
        );
    }
    println!(
        "Frames: {} requested, {} ready, {} failed",
        timing.frames_requested, timing.frames_ready, timing.frames_failed
    );

    if let Some(d) = &timing.request_to_ready {
        let ms = |ns: u64| ns as f64 / 1e6;
        println!("\nCapture request to ready event ({} frames):", d.count);
        println!(
            "  min {:.3} ms  median {:.3} ms  p95 {:.3} ms  p99 {:.3} ms  max {:.3} ms",
            ms(d.min_ns),
            ms(d.median_ns),
            ms(d.p95_ns),
            ms(d.p99_ns),
            ms(d.max_ns)
        );
        println!("  jitter (standard deviation): {:.3} ms", d.jitter_ns / 1e6);
    }

    println!();
    intervals::print(&timing.ready_interval, "ready events");
    if timing.presentation_times_left_out > 0 {
        println!(
            "Presentation times not used in presentation_interval: {}",
            crate::timing::OneClock::left_out(timing.presentation_times_left_out)
        );
    }
    if let Some(rate) = timing.estimated_capture_rate_hz {
        println!(
            "Estimated capture rate: {rate:.1} per second (an estimate, computed from the median \
             interval between ready events; it is the rate this probe's own request loop \
             reached, not the output's refresh rate)"
        );
    }

    match (timing.mean_damage_rects, timing.mean_damage_area_px) {
        (Some(rects), Some(area)) => {
            println!(
                "\nDamage per ready frame: {rects:.1} rectangles, {area:.0} pixels on average"
            );
        }
        _ => println!("\nDamage: not computed (no frame became ready)"),
    }
    if let Some(cursor) = &timing.cursor {
        print!("\n{}", cursor_text(cursor));
    }
}

pub(crate) fn print_summary(records: &[Record]) {
    use std::collections::BTreeMap;

    println!("Records emitted: {}", records.len());
    let mut by_member: BTreeMap<&str, usize> = BTreeMap::new();
    for r in records {
        *by_member.entry(r.member.as_str()).or_default() += 1;
    }
    println!("\nBy member:");
    for (m, n) in &by_member {
        println!("  {m:<20} {n}");
    }

    // The compositor's time for a frame and the instrument's time for its
    // ready event, shown side by side and never as one interval.
    let presented = records
        .iter()
        .find_map(|r| r.stamp("presentation").map(|stamp| (r, stamp)));
    let ready = records
        .iter()
        .find(|r| r.member == "ready")
        .and_then(|r| r.stamp("observed"));
    if let (Some((record, presented)), Some(ready)) = (presented, ready) {
        println!("\nTwo clocks, kept apart:");
        println!(
            "  {}: the compositor's time {} ns ({:?})",
            record.member, presented.value_ns, presented.clock
        );
        println!(
            "  ready: the instrument's arrival time {} ns ({:?})",
            ready.value_ns, ready.clock
        );
        println!("  No interval is computed between the two.");
    }

    if records.iter().any(|r| r.member == "dmabuf_format") {
        println!(
            "\nNote: dmabuf_format is recorded verbatim. `capture probe` does not summarize it."
        );
    }

    let windows = frame_timing::toplevels_listed(records);
    if !windows.is_empty() {
        println!("\nWindows the compositor listed: {}", windows.len());
        let or_none = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
        for window in &windows {
            println!(
                "  app id `{}`, title `{}`, identifier `{}`{}",
                or_none(&window.app_id),
                or_none(&window.title),
                or_none(&window.identifier),
                if window.closed {
                    " (closed during the capture)"
                } else {
                    ""
                }
            );
        }
    }
    let timing = frame_timing::summarize(records, &EXT_IMAGE_COPY);
    if timing.window.is_some() {
        println!("{}", source_line(&timing));
    }
    if let Some(cursor) = &timing.cursor {
        print!("\n{}", cursor_text(cursor));
    }
}

#[cfg(test)]
mod tests {
    use clap::ValueEnum;

    use super::*;

    fn globals(interfaces: &[&str]) -> Vec<Global> {
        interfaces
            .iter()
            .zip(1u32..)
            .map(|(interface, name)| Global {
                name,
                interface: (*interface).to_owned(),
                version: 1,
            })
            .collect()
    }

    /// Pick with these globals, the portal in this state, and no dialogs
    /// allowed unless said.
    fn pick(
        interfaces: &[&str],
        portal: PortalOffer,
        choice: RouteChoice,
        allow_dialogs: bool,
    ) -> Result<Route, Fault> {
        let globals = globals(interfaces);
        choose_route(
            &Offered {
                globals: &globals,
                no_registry: None,
                portal,
            },
            choice,
            allow_dialogs,
        )
    }

    const SWAY_1_9: [&str; 3] = ["wl_shm", "wl_output", "zwlr_screencopy_manager_v1"];
    const BOTH: [&str; 5] = [
        "wl_shm",
        "wl_output",
        "zwlr_screencopy_manager_v1",
        "ext_image_copy_capture_manager_v1",
        "ext_output_image_capture_source_manager_v1",
    ];
    /// What GNOME and KDE advertise, as far as capture goes: nothing.
    const NO_PROTOCOL: [&str; 2] = ["wl_shm", "wl_output"];

    #[test]
    fn a_compositor_with_only_wlr_screencopy_is_captured_through_it() {
        let route = pick(&SWAY_1_9, PortalOffer::NotAsked, RouteChoice::Auto, false).unwrap();
        assert_eq!(route.way, Way::Protocol(WLR_SCREENCOPY));
        assert!(route.why.contains("zwlr_screencopy_manager_v1"));
        assert!(route.why.contains("ext_image_copy_capture_manager_v1"));
    }

    #[test]
    fn a_compositor_with_both_is_captured_through_ext_image_copy_and_says_so() {
        let route = pick(&BOTH, PortalOffer::NotAsked, RouteChoice::Auto, false).unwrap();
        assert_eq!(route.way, Way::Protocol(EXT_IMAGE_COPY));
        assert!(route.why.contains("--route wlr-screencopy"));

        // The older protocol is still reachable by name.
        let asked = pick(
            &BOTH,
            PortalOffer::NotAsked,
            RouteChoice::WlrScreencopy,
            false,
        )
        .unwrap();
        assert_eq!(asked.way, Way::Protocol(WLR_SCREENCOPY));
        assert!(asked.why.contains("asked for"));
    }

    #[test]
    fn half_of_the_ext_protocol_is_not_the_ext_route() {
        let half = [
            "wl_shm",
            "ext_image_copy_capture_manager_v1",
            "zwlr_screencopy_manager_v1",
        ];
        let route = pick(&half, PortalOffer::NotAsked, RouteChoice::Auto, false).unwrap();
        assert_eq!(route.way, Way::Protocol(WLR_SCREENCOPY));
        assert!(has_capture_protocol(&globals(&half)));
        assert!(!has_capture_protocol(&globals(&[
            "ext_image_copy_capture_manager_v1"
        ])));
    }

    #[test]
    fn a_desktop_with_only_the_portal_is_captured_through_it_once_dialogs_are_allowed() {
        let route = pick(&NO_PROTOCOL, PortalOffer::Offered, RouteChoice::Auto, true).unwrap();
        assert_eq!(route.way, Way::Portal);
        assert_eq!(route.way.mechanism_id(), "portal-screencast");
        // The reason names what is missing and what let the dialog be opened.
        assert!(route.why.contains("ext_image_copy_capture_manager_v1"));
        assert!(route.why.contains("zwlr_screencopy_manager_v1"));
        assert!(route.why.contains("the portal exports ScreenCast"));
        assert!(route.why.contains("--allow-dialogs"));
    }

    #[test]
    fn the_portal_route_is_never_taken_without_being_allowed_or_asked_for() {
        // The route is there, and a dialog is not something `auto` opens.
        let fault = pick(&NO_PROTOCOL, PortalOffer::Offered, RouteChoice::Auto, false).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("shows a permission dialog"));
        assert!(fault.message.contains("--allow-dialogs"));
        assert!(fault.message.contains("--route portal"));

        // Asked for by name, it is taken, with or without the flag.
        for allowed in [false, true] {
            let asked = pick(
                &NO_PROTOCOL,
                PortalOffer::NotAsked,
                RouteChoice::Portal,
                allowed,
            )
            .unwrap();
            assert_eq!(asked.way, Way::Portal);
            assert!(asked.why.contains("asked for"));
        }
    }

    #[test]
    fn a_wayland_protocol_is_preferred_to_the_portal_even_with_dialogs_allowed() {
        let route = pick(&SWAY_1_9, PortalOffer::Offered, RouteChoice::Auto, true).unwrap();
        assert_eq!(route.way, Way::Protocol(WLR_SCREENCOPY));
    }

    #[test]
    fn a_session_with_no_route_is_not_available_and_names_all_three() {
        let fault = pick(
            &NO_PROTOCOL,
            PortalOffer::NotOffered,
            RouteChoice::Auto,
            true,
        )
        .unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("ext_image_copy_capture_manager_v1"));
        assert!(fault.message.contains("zwlr_screencopy_manager_v1"));
        assert!(fault.message.contains("no ScreenCast interface"));
        assert!(fault.message.contains("ScreenCast portal"));
    }

    #[test]
    fn a_portal_that_could_not_be_asked_is_said_to_be_unknown_and_not_absent() {
        let fault = pick(
            &NO_PROTOCOL,
            PortalOffer::Unknown("no session bus".to_owned()),
            RouteChoice::Auto,
            true,
        )
        .unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("could not be read: no session bus"));
        assert!(!fault.message.contains("no ScreenCast interface"));
    }

    #[test]
    fn the_portal_offers_the_route_exactly_when_it_exports_screen_cast() {
        let exported = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        assert_eq!(
            offer_among(&exported(&[
                "org.freedesktop.DBus.Properties",
                "org.freedesktop.portal.RemoteDesktop",
                "org.freedesktop.portal.ScreenCast",
            ])),
            PortalOffer::Offered
        );
        // The interfaces of a portal's own introspection document, which
        // lists ScreenCast among them.
        let listed = portal::exported_interfaces(include_str!(
            "../../../tests/fixtures/portal-introspection.xml"
        ));
        assert_eq!(offer_among(&listed), PortalOffer::Offered);
        assert_eq!(
            offer_among(&exported(&["org.freedesktop.portal.Screenshot"])),
            PortalOffer::NotOffered
        );
        assert_eq!(offer_among(&[]), PortalOffer::NotOffered);
    }

    #[test]
    fn a_session_with_no_wayland_display_can_still_go_through_the_portal() {
        let offered = Offered {
            globals: &[],
            no_registry: Some("WAYLAND_DISPLAY is not set"),
            portal: PortalOffer::Offered,
        };
        let route = choose_route(&offered, RouteChoice::Auto, true).unwrap();
        assert_eq!(route.way, Way::Portal);
        assert!(route.why.contains("WAYLAND_DISPLAY is not set"));

        let refused = choose_route(&offered, RouteChoice::Auto, false).unwrap_err();
        assert!(refused.message.contains("WAYLAND_DISPLAY is not set"));
        assert!(refused.message.contains("--allow-dialogs"));
    }

    #[test]
    fn a_route_asked_for_by_name_is_used_without_reading_the_session() {
        let route = pick(&[], PortalOffer::NotAsked, RouteChoice::ExtImageCopy, false).unwrap();
        assert_eq!(route.way, Way::Protocol(EXT_IMAGE_COPY));
    }

    #[test]
    fn the_route_names_on_the_command_line_are_the_routes_names() {
        let names: Vec<String> = RouteChoice::value_variants()
            .iter()
            .filter_map(clap::ValueEnum::to_possible_value)
            .map(|value| value.get_name().to_owned())
            .collect();
        assert_eq!(
            names,
            ["auto", "ext-image-copy", "wlr-screencopy", "portal"]
        );
    }

    #[test]
    fn the_summary_says_which_route_was_taken_and_why() {
        let route = pick(&SWAY_1_9, PortalOffer::NotAsked, RouteChoice::Auto, false).unwrap();
        let json = serde_json::to_value(ObserveSummary {
            route: RouteTaken::of(&route),
            windows_listed: Vec::new(),
            window: None,
            cursor: None,
            markers: None,
            negotiation: None,
            compositor_cost: None,
        })
        .unwrap();
        assert_eq!(json["route"]["protocol"], "wlr-screencopy");
        assert_eq!(json["route"]["mechanism_id"], "wlr-screencopy");
        assert!(
            json["route"]["chosen_because"]
                .as_str()
                .unwrap()
                .contains("zwlr_screencopy_manager_v1")
        );

        let portal = pick(&NO_PROTOCOL, PortalOffer::Offered, RouteChoice::Auto, true).unwrap();
        let json = serde_json::to_value(ObserveSummary {
            route: RouteTaken::of(&portal),
            windows_listed: Vec::new(),
            window: None,
            cursor: None,
            markers: None,
            negotiation: None,
            compositor_cost: None,
        })
        .unwrap();
        assert_eq!(json["route"]["protocol"], "ScreenCast portal and PipeWire");
        assert_eq!(json["route"]["mechanism_id"], "portal-screencast");
    }

    fn route_args(line: &[&str]) -> RouteArgs {
        #[derive(clap::Parser)]
        struct Line {
            #[command(flatten)]
            route: RouteArgs,
        }
        <Line as clap::Parser>::try_parse_from(line).unwrap().route
    }

    #[test]
    fn pixel_formats_default_to_the_offer_made_before_the_option_and_are_the_portal_routes() {
        use crate::dissect::capture::pixel_formats::PIXEL_FORMATS;

        #[derive(clap::Parser, Debug)]
        struct Line {
            #[command(flatten)]
            route: RouteArgs,
        }
        assert_eq!(route_args(&["x"]).pixel_formats.ids(), PIXEL_FORMATS);
        assert_eq!(
            route_args(&["x", "--pixel-formats", "RGBx,BGRx"])
                .pixel_formats
                .ids(),
            [7, 8]
        );
        let bad = <Line as clap::Parser>::try_parse_from(["x", "--pixel-formats", "NV12"]);
        assert!(bad.is_err());

        let bounds = Bounds {
            timeout_secs: 0,
            person: Arc::default(),
            window: Arc::default(),
        };
        let wlr = pick(&SWAY_1_9, PortalOffer::NotAsked, RouteChoice::Auto, false).unwrap();
        let asked = route_args(&["x", "--pixel-formats", "RGBx"]);
        let plan = CapturePlan {
            duration: Duration::from_secs(1),
            window: Arc::default(),
            output: None,
            every_output: false,
            capture_window: None,
            capture_cursor: false,
            frame_limit: None,
            read_markers: false,
            memory_buffers: false,
            modifiers: ModifierChoice::Auto,
            pixel_formats: asked.pixel_formats.clone(),
            hold: None,
            dmabuf_map: true,
            buffers: BufferKind::Shm,
        };
        let fault = dissector_of(&wlr, plan, &asked, &bounds, false)
            .err()
            .unwrap();
        assert!(
            fault.message.contains("--pixel-formats does not apply"),
            "{}",
            fault.message
        );
    }

    #[test]
    fn holding_buffers_is_a_count_or_all_for_a_time_and_is_the_portal_routes() {
        #[derive(clap::Parser, Debug)]
        struct Line {
            #[command(flatten)]
            route: RouteArgs,
        }

        assert_eq!(route_args(&["x"]).hold_plan(), None);
        let counted = route_args(&["x", "--hold-buffers", "4", "--hold-for", "500ms"]);
        assert_eq!(
            counted.hold_plan(),
            Some(HoldPlan {
                count: Some(4),
                for_: Duration::from_millis(500)
            })
        );
        // `all` is every buffer, and the time is two seconds unless said.
        let all = route_args(&["x", "--hold-buffers", "all"]);
        assert_eq!(
            all.hold_plan(),
            Some(HoldPlan {
                count: None,
                for_: Duration::from_secs(2)
            })
        );
        for bad in [
            &["x", "--hold-buffers", "0"][..],
            &["x", "--hold-buffers", "some"],
            &["x", "--hold-for", "1s"],
        ] {
            assert!(
                <Line as clap::Parser>::try_parse_from(bad).is_err(),
                "{bad:?}"
            );
        }

        let wlr = pick(&SWAY_1_9, PortalOffer::NotAsked, RouteChoice::Auto, false).unwrap();
        let fault = refuse_portal_only_flags(&wlr, &all).unwrap_err();
        assert!(
            fault.message.contains("--hold-buffers does not apply"),
            "{}",
            fault.message
        );
        let portal = Route {
            way: Way::Portal,
            why: "it was asked for with --route".to_owned(),
        };
        assert!(refuse_portal_only_flags(&portal, &all).is_ok());
    }

    #[test]
    fn a_quiet_reference_is_a_number_of_seconds_and_is_asked_for_only_by_observe() {
        #[derive(clap::Parser)]
        struct Line {
            #[command(flatten)]
            observe: CaptureObserveArgs,
        }
        let parse = |line: &[&str]| <Line as clap::Parser>::try_parse_from(line);
        assert_eq!(parse(&["x"]).unwrap().observe.quiet_reference, None);
        assert_eq!(
            parse(&["x", "--quiet-reference", "10"])
                .unwrap()
                .observe
                .quiet_reference,
            Some(10)
        );
        assert!(parse(&["x", "--quiet-reference", "soon"]).is_err());
    }

    #[test]
    fn an_output_named_for_the_portal_route_is_refused_and_not_ignored() {
        let bounds = Bounds {
            timeout_secs: 0,
            person: Arc::default(),
            window: Arc::default(),
        };
        let portal = Route {
            way: Way::Portal,
            why: "it was asked for with --route".to_owned(),
        };
        let plan = |output: Option<&str>| CapturePlan {
            duration: Duration::from_secs(1),
            window: Arc::default(),
            output: output.map(str::to_owned),
            every_output: false,
            capture_window: None,
            capture_cursor: false,
            frame_limit: None,
            read_markers: false,
            memory_buffers: false,
            modifiers: ModifierChoice::Auto,
            pixel_formats: PixelFormats::default(),
            hold: None,
            dmabuf_map: true,
            buffers: BufferKind::Shm,
        };
        let args = route_args(&["x", "--route", "portal"]);

        let Err(fault) = dissector_of(&portal, plan(Some("DP-1")), &args, &bounds, true) else {
            panic!("an output cannot be chosen through the portal");
        };
        assert!(fault.message.contains("--output DP-1 does not apply"));

        let dissector = dissector_of(&portal, plan(None), &args, &bounds, true).unwrap();
        assert_eq!(dissector.descriptor().mechanism_id, "portal-screencast");
        assert!(dissector.descriptor().gates.permission_dialog);
    }

    #[test]
    fn the_dialog_flags_default_to_closed_and_two_minutes() {
        let default = route_args(&["x"]);
        assert_eq!(default.route, RouteChoice::Auto);
        assert!(!default.allow_dialogs);
        assert_eq!(default.dialog.dialog_timeout, 120);

        let open = route_args(&["x", "--allow-dialogs", "--dialog-timeout", "0"]);
        assert!(open.allow_dialogs);
        assert_eq!(open.dialog.dialog_timeout, 0);
    }

    #[test]
    fn no_pixel_is_read_unless_it_is_asked_for() {
        let default = route_args(&["x"]);
        assert!(!default.read_markers && !default.memory_buffers);
        let reading = route_args(&["x", "--read-markers", "--memory-buffers"]);
        assert!(reading.read_markers && reading.memory_buffers);

        // Without the flag the summary has no member for markers at all.
        let route = pick(&SWAY_1_9, PortalOffer::NotAsked, RouteChoice::Auto, false).unwrap();
        assert!(markers_read(&route, &default, &[]).is_none());
        let json = serde_json::to_value(ObserveSummary {
            route: RouteTaken::of(&route),
            windows_listed: Vec::new(),
            window: None,
            cursor: None,
            markers: markers_read(&route, &default, &[]),
            negotiation: None,
            compositor_cost: None,
        })
        .unwrap();
        assert!(json.get("markers").is_none());
        // With it, the account is there also when no buffer came.
        let json = serde_json::to_value(ObserveSummary {
            route: RouteTaken::of(&route),
            windows_listed: Vec::new(),
            window: None,
            cursor: None,
            markers: markers_read(&route, &reading, &[]),
            negotiation: None,
            compositor_cost: None,
        })
        .unwrap();
        assert_eq!(json["markers"]["buffers"], 0);
        assert_eq!(json["markers"]["decoded"], 0);
    }

    #[test]
    fn modifiers_are_the_portal_routes_and_default_to_the_offer_made_before_the_option() {
        assert_eq!(route_args(&["x"]).modifiers, ModifierChoice::Auto);
        assert_eq!(
            route_args(&["x", "--modifiers", "all"]).modifiers,
            ModifierChoice::All
        );
        assert_eq!(
            route_args(&["x", "--modifiers", "0x100000000000009,linear"]).modifiers,
            ModifierChoice::Listed(vec![0x0100_0000_0000_0009, 0])
        );
        let bounds = Bounds {
            timeout_secs: 0,
            person: Arc::default(),
            window: Arc::default(),
        };
        let plan = || CapturePlan {
            duration: Duration::from_secs(1),
            window: Arc::default(),
            output: None,
            every_output: false,
            capture_window: None,
            capture_cursor: false,
            frame_limit: None,
            read_markers: false,
            memory_buffers: false,
            modifiers: ModifierChoice::All,
            pixel_formats: PixelFormats::default(),
            hold: None,
            dmabuf_map: true,
            buffers: BufferKind::Shm,
        };
        let portal = Route {
            way: Way::Portal,
            why: "it was asked for with --route".to_owned(),
        };
        let asked = route_args(&["x", "--modifiers", "all"]);
        assert!(dissector_of(&portal, plan(), &asked, &bounds, true).is_ok());
        // A Wayland capture protocol negotiates no format.
        let screencopy = Route {
            way: Way::Protocol(WLR_SCREENCOPY),
            why: String::new(),
        };
        let Err(fault) = dissector_of(&screencopy, plan(), &asked, &bounds, true) else {
            panic!("a Wayland capture protocol has no modifier to offer");
        };
        assert!(fault.message.contains("--modifiers does not apply"));
        // And a consumer of memory only offers no DMA-BUF format.
        let memory = route_args(&["x", "--modifiers", "linear", "--memory-buffers"]);
        let Err(fault) = dissector_of(&portal, plan(), &memory, &bounds, true) else {
            panic!("memory buffers have no modifier");
        };
        assert!(fault.message.contains("does not go with --memory-buffers"));
    }

    #[test]
    fn memory_buffers_asked_of_a_wayland_protocol_are_refused_and_not_ignored() {
        let bounds = Bounds {
            timeout_secs: 0,
            person: Arc::default(),
            window: Arc::default(),
        };
        let plan = || CapturePlan {
            duration: Duration::from_secs(1),
            window: Arc::default(),
            output: None,
            every_output: false,
            capture_window: None,
            capture_cursor: false,
            frame_limit: None,
            read_markers: true,
            memory_buffers: true,
            modifiers: ModifierChoice::Auto,
            pixel_formats: PixelFormats::default(),
            hold: None,
            dmabuf_map: true,
            buffers: BufferKind::Shm,
        };
        let args = route_args(&["x", "--read-markers", "--memory-buffers"]);
        for way in [Way::Protocol(WLR_SCREENCOPY), Way::Protocol(EXT_IMAGE_COPY)] {
            let route = Route {
                way,
                why: "it was asked for with --route".to_owned(),
            };
            let Err(fault) = dissector_of(&route, plan(), &args, &bounds, true) else {
                panic!("a Wayland protocol's buffers are memory already");
            };
            assert!(fault.message.contains("--memory-buffers does not apply"));
            assert!(fault.message.contains(way.name()));
        }
        let portal = Route {
            way: Way::Portal,
            why: "it was asked for with --route".to_owned(),
        };
        assert!(dissector_of(&portal, plan(), &args, &bounds, true).is_ok());
        // Reading alone is every route's.
        let reading = route_args(&["x", "--read-markers"]);
        let screencopy = Route {
            way: Way::Protocol(WLR_SCREENCOPY),
            why: String::new(),
        };
        assert!(dissector_of(&screencopy, plan(), &reading, &bounds, true).is_ok());

        // The helper's flag: The portal route's, with pixel reading, and
        // never with a consumer of memory only.
        let unmapped = route_args(&["x", "--read-markers", "--no-dmabuf-map"]);
        assert!(unmapped.no_dmabuf_map && !reading.no_dmabuf_map);
        assert!(dissector_of(&portal, plan(), &unmapped, &bounds, true).is_ok());
        let refused = |route: &Route, line: &[&str]| {
            let Err(fault) = dissector_of(route, plan(), &route_args(line), &bounds, true) else {
                panic!("{line:?} is refused");
            };
            fault.message
        };
        assert!(
            refused(&screencopy, &["x", "--read-markers", "--no-dmabuf-map"])
                .starts_with("--no-dmabuf-map does not apply to wlr-screencopy")
        );
        assert!(
            refused(&portal, &["x", "--no-dmabuf-map"])
                .starts_with("--no-dmabuf-map goes with --read-markers")
        );
        assert!(
            refused(
                &portal,
                &["x", "--read-markers", "--memory-buffers", "--no-dmabuf-map"]
            )
            .starts_with("--no-dmabuf-map does not go with --memory-buffers")
        );
    }

    #[test]
    fn dmabuf_buffers_are_made_on_ext_image_copy_alone_and_say_when_the_build_has_none() {
        #[derive(clap::Parser)]
        struct Line {
            #[command(flatten)]
            route: RouteArgs,
        }
        assert_eq!(route_args(&["x"]).buffers, BufferKind::Shm);
        let args = route_args(&["x", "--buffers", "dmabuf"]);
        assert_eq!(args.buffers, BufferKind::Dmabuf);
        assert!(<Line as clap::Parser>::try_parse_from(["x", "--buffers", "gpu"]).is_err());
        let bounds = Bounds {
            timeout_secs: 0,
            person: Arc::default(),
            window: Arc::default(),
        };
        let plan = || CapturePlan {
            buffers: BufferKind::Dmabuf,
            ..CapturePlan::unattended(Arc::default())
        };
        let asked = |way| Route {
            way,
            why: "it was asked for with --route".to_owned(),
        };
        for way in [Way::Protocol(WLR_SCREENCOPY), Way::Portal] {
            let Err(fault) = dissector_of(&asked(way), plan(), &args, &bounds, true) else {
                panic!("{way:?} took --buffers dmabuf");
            };
            assert_eq!(fault.kind, FaultKind::Failed);
            assert!(
                fault
                    .message
                    .starts_with("--buffers dmabuf applies to ext-image-copy-capture-v1 only"),
                "{}",
                fault.message
            );
        }
        let ext = asked(Way::Protocol(EXT_IMAGE_COPY));
        let unmapped = route_args(&[
            "x",
            "--buffers",
            "dmabuf",
            "--read-markers",
            "--no-dmabuf-map",
        ]);
        #[cfg(feature = "dmabuf")]
        {
            assert!(dissector_of(&ext, plan(), &args, &bounds, true).is_ok());
            // The helper's flag turns off the reading of the instrument's
            // own DMA-BUF too.
            assert!(dissector_of(&ext, plan(), &unmapped, &bounds, true).is_ok());
        }
        #[cfg(not(feature = "dmabuf"))]
        for line in [&args, &unmapped] {
            let Err(fault) = dissector_of(&ext, plan(), line, &bounds, true) else {
                panic!("a build without the feature made a DMA-BUF");
            };
            assert_eq!(fault.kind, FaultKind::NotAvailable);
            assert!(
                fault.message.contains("`dmabuf` cargo feature"),
                "{}",
                fault.message
            );
        }
    }

    #[test]
    fn a_window_and_a_cursor_session_are_sources_of_one_protocol_only() {
        let plan = || CapturePlan {
            duration: Duration::from_secs(1),
            window: Arc::default(),
            output: None,
            every_output: false,
            capture_window: Some(ANIMATION_APP_ID.to_owned()),
            capture_cursor: true,
            frame_limit: None,
            read_markers: false,
            memory_buffers: false,
            modifiers: ModifierChoice::Auto,
            pixel_formats: PixelFormats::default(),
            hold: None,
            dmabuf_map: true,
            buffers: BufferKind::Shm,
        };
        let bounds = Bounds {
            timeout_secs: 30,
            person: Arc::default(),
            window: Arc::default(),
        };
        let asked = |way| Route {
            way,
            why: "it was asked for with --route".to_owned(),
        };
        // With no value, --window names the animation's window.
        let args = route_args(&["x", "--window", "--cursor"]);
        assert_eq!(args.window.as_deref(), Some("dsido-screen-animate"));
        assert!(args.cursor);
        let named = route_args(&["x", "--window", "org.example.Editor"]);
        assert_eq!(named.window.as_deref(), Some("org.example.Editor"));
        assert!(route_args(&["x"]).window.is_none());

        let ext = asked(Way::Protocol(EXT_IMAGE_COPY));
        assert!(dissector_of(&ext, plan(), &args, &bounds, false).is_ok());
        for way in [Way::Protocol(WLR_SCREENCOPY), Way::Portal] {
            let Err(refused) = dissector_of(&asked(way), plan(), &args, &bounds, false) else {
                panic!("{way:?} took a window");
            };
            assert_eq!(refused.kind, FaultKind::NotAvailable);
            assert!(
                refused.message.contains("ext-image-copy-capture-v1"),
                "{refused}"
            );
            assert!(
                refused.message.contains("--source-types window"),
                "{refused}"
            );
        }
        // An output and a window are two sources, and one capture has one.
        let mut both = plan();
        both.output = Some("DP-1".to_owned());
        let Err(two) = dissector_of(&ext, both, &args, &bounds, false) else {
            panic!("an output and a window were both taken");
        };
        assert!(two.message.contains("Give one"), "{two}");
        // The cursor alone is refused there too.
        let cursor_only = route_args(&["x", "--cursor"]);
        assert!(
            dissector_of(
                &asked(Way::Protocol(WLR_SCREENCOPY)),
                plan(),
                &cursor_only,
                &bounds,
                false
            )
            .is_err()
        );
    }

    #[test]
    fn the_file_a_capture_is_told_to_end_on_ends_its_window_when_it_appears() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("animate.done");
        let window = Arc::new(crate::cli::RequestedWindow::default());
        let watch = UntilFile::watch(&path, &window).unwrap();
        std::thread::sleep(UNTIL_FILE_RECHECK * 3);
        assert_eq!(window.cut(), None);
        std::fs::write(&path, b"").unwrap();
        let began = std::time::Instant::now();
        while window.cut().is_none() && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(window.cut(), Some(crate::capture::CutShortBy::UntilFile));
        drop(watch);

        // Something that is there already would end the run at once.
        let refused = UntilFile::watch(&path, &window).err().unwrap();
        assert_eq!(refused.kind, FaultKind::Failed);
        assert!(refused.message.contains("there already"), "{refused}");

        // A watch that is dropped ends nothing afterwards.
        let later = dir.path().join("later.done");
        let untouched = Arc::new(crate::cli::RequestedWindow::default());
        drop(UntilFile::watch(&later, &untouched).unwrap());
        std::thread::sleep(UNTIL_FILE_RECHECK * 2);
        std::fs::write(&later, b"").unwrap();
        std::thread::sleep(UNTIL_FILE_RECHECK * 3);
        assert_eq!(untouched.cut(), None);
    }

    #[cfg(feature = "input")]
    #[test]
    fn the_window_captured_by_default_is_the_one_the_animation_opens() {
        assert_eq!(
            ANIMATION_APP_ID,
            crate::dissect::input::witness::ANIMATION_APP_ID
        );
    }
}
