//! dsisee application: the watching tool.
//!
//! dsisee reads and records how the desktop's interfaces behave. It contains no
//! command that injects input or alters the machine, which is what makes it
//! safe to run anywhere, including on a machine being diagnosed for a bug
//! report. Commands that change something live in `dsido`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::capture::CaptureSink;
use crate::cli::{self, Bounds, GlobalFlags, LimitedBy};
use crate::dissect::audio;
use crate::dissect::capture::{pipewire_graph, pipewire_profiler};
use crate::dissect::input::libei_install;
use crate::dissect::protocols::{portal, wayland_registry};
use crate::dissect::session::compositor;
use crate::help::{self, Category, CommandDoc, HelpPages};
use crate::lens::health::{self, HealthSummary};
use crate::observe;

const BIN: &str = "dsisee";

/// Watch how programs see and control a Linux desktop. Reads and records; never changes anything.
#[derive(Parser)]
#[command(
    name = "dsisee",
    version,
    disable_help_subcommand = true,
    after_help = crate::dsisee::after_help()
)]
struct Cli {
    #[command(flatten)]
    flags: GlobalFlags,

    /// Also write the command's capture, as JSON, to this file
    #[arg(global = true, long, value_name = "FILE")]
    out: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "XDG Desktop Portal: interfaces, backends, properties, name ownership")]
    Portal {
        #[command(subcommand)]
        action: PortalAction,
    },
    #[command(about = "PipeWire: object graph and driver timing")]
    Pipewire {
        #[command(subcommand)]
        action: PipewireAction,
    },
    #[command(about = "Compositor identity and Wayland protocol list")]
    Wayland {
        #[command(subcommand)]
        action: WaylandAction,
    },
    #[command(about = "Login session state from systemd-logind")]
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },
    #[command(about = "libei input, read-only: what is installed, connection probe, event records")]
    Eis {
        #[command(subcommand)]
        action: EisAction,
    },
    #[command(
        about = "Input routes: What is advertised, a witness window, the InputCapture portal"
    )]
    Input {
        #[command(subcommand)]
        action: InputAction,
    },
    #[cfg(feature = "capture")]
    #[command(
        about = "Screen capture, by Wayland protocol or the ScreenCast portal: Timing and records"
    )]
    Capture {
        #[command(subcommand)]
        action: CaptureAction,
    },
    #[command(about = "The clipboard: Which routes a desktop offers, and the selections seen")]
    Clipboard {
        #[command(subcommand)]
        action: ClipboardAction,
    },
    #[command(about = "Outputs: Each screen as each interface describes it")]
    Output {
        #[command(subcommand)]
        action: OutputAction,
    },
    #[command(
        about = "Audio: The audio part of the PipeWire graph, and a stream on a sink's monitor"
    )]
    Audio {
        #[command(subcommand)]
        action: AudioAction,
    },
    #[command(about = "Run every dissector that may run and emit one capture")]
    Observe(ObserveArgs),
    #[command(about = "Run observe, then print the health summary of that capture")]
    Check(ObserveArgs),
    #[command(about = "Show command help: all commands, one group, or one command")]
    Help {
        /// A command ("portal diagnose") or a group ("portal")
        command: Vec<String>,
    },
}

/// The capture `check` took, with the health summary read from it.
#[derive(serde::Serialize)]
struct Checked<'a> {
    #[serde(flatten)]
    capture: &'a crate::capture::Capture,
    health: &'a HealthSummary,
}

#[derive(clap::Args)]
struct ObserveArgs {
    /// Also run the dissectors that show a permission dialog
    #[cfg(any(feature = "eis", feature = "capture"))]
    #[arg(long)]
    allow_dialogs: bool,

    #[cfg(any(feature = "eis", feature = "capture"))]
    #[command(flatten)]
    dialog: cli::DialogArgs,

    #[command(flatten)]
    wake: portal::WakeArgs,
}

#[cfg(any(feature = "eis", feature = "capture"))]
fn observe_options(args: &ObserveArgs, bounds: &Bounds, json: bool) -> observe::Options {
    observe::Options {
        allow_dialogs: args.allow_dialogs,
        wake: args.wake,
        dialog: args.dialog.wait(&bounds.person, json),
        window: Arc::clone(&bounds.window),
    }
}

/// With neither the eis nor the capture feature no dissector shows a dialog,
/// so there is nothing to allow.
#[cfg(not(any(feature = "eis", feature = "capture")))]
fn observe_options(args: &ObserveArgs, bounds: &Bounds, _json: bool) -> observe::Options {
    observe::Options {
        allow_dialogs: false,
        wake: args.wake,
        window: Arc::clone(&bounds.window),
    }
}

#[derive(Subcommand)]
enum PortalAction {
    #[command(about = "Record the portal's interfaces, backends and properties")]
    Diagnose(portal::PortalDiagnoseArgs),
    #[command(about = "Record the portal, then watch its bus names change owner")]
    Probe(portal::PortalProbeArgs),
}

#[derive(Subcommand)]
enum PipewireAction {
    #[command(about = "Record the PipeWire object graph from pw-dump")]
    Diagnose,
    #[command(about = "Record pw-profiler output and summarize driver cycle timing")]
    Probe(pipewire_profiler::PipewireProbeArgs),
}

#[derive(Subcommand)]
enum WaylandAction {
    #[command(about = "Record the compositor's process and version, with each fact's source")]
    Diagnose,
    #[command(about = "Record the Wayland globals, then sort them by a built-in table")]
    Protocols,
}

#[derive(Subcommand)]
enum SessionAction {
    #[command(about = "Record each login session's state as a snapshot")]
    Logind(crate::dissect::session::logind::LogindObserveArgs),
    #[command(
        name = "remote-desktop",
        about = "Read the draft interface for remote desktop servers from the session bus"
    )]
    RemoteDesktop,
}

#[derive(Subcommand)]
enum EisAction {
    #[command(about = "Record what of libei is installed and which compositor is running")]
    Diagnose(libei_install::EisDiagnoseArgs),
    #[cfg(feature = "eis")]
    #[command(about = "Open a libei connection through the portal and report its life")]
    Probe(crate::dissect::input::eis::EisProbeArgs),
    #[cfg(feature = "eis")]
    #[command(about = "Record every libei event from a portal connection")]
    Observe(crate::dissect::input::eis::EisObserveArgs),
}

#[derive(Subcommand)]
enum InputAction {
    #[command(about = "Say which input routes this desktop advertises, in both directions")]
    Routes,
    #[cfg(feature = "input")]
    #[command(about = "Open a window and record the input events delivered to it")]
    Witness(crate::dissect::input::witness::WitnessArgs),
    #[cfg(feature = "eis")]
    #[command(about = "Open an InputCapture portal session and record what the portal reports")]
    Capture(crate::dissect::input::input_capture::InputCaptureArgs),
}

#[cfg(feature = "capture")]
#[derive(Subcommand)]
enum CaptureAction {
    #[command(about = "Capture frames and summarize their timing, with gaps")]
    Probe(crate::dissect::capture::route::CaptureProbeArgs),
    #[command(about = "Record every capture session and frame event")]
    Observe(crate::dissect::capture::route::CaptureObserveArgs),
}

#[derive(Subcommand)]
enum ClipboardAction {
    #[command(about = "Say which routes to the clipboard this desktop offers")]
    Routes,
    #[cfg(feature = "clipboard")]
    #[command(about = "Record the selections through one route, and read content on request")]
    Observe(crate::dissect::clipboard::route::ClipboardObserveArgs),
}

#[derive(Subcommand)]
enum OutputAction {
    #[command(about = "Record every output through each interface that describes it")]
    Observe(crate::dissect::output::observe::OutputObserveArgs),
}

#[derive(Subcommand)]
enum AudioAction {
    #[command(about = "Record the PipeWire graph and say what of it is audio")]
    Observe,
    #[command(about = "Listen on a sink's monitor: Formats, buffers, timing, markers heard")]
    Stream(crate::dissect::audio::stream::AudioStreamArgs),
}

/// dsisee's command registry, rendered through the shared `help` formatters.
/// An entry is compiled only when its command is.
static COMMANDS: &[CommandDoc] = &[
    CommandDoc {
        name: "portal diagnose",
        aliases: &[],
        category: Category::Portal,
        summary: "Record the portal's interfaces, backends and properties",
        syntax: "portal diagnose [--wake-portal | --wake-services]",
        args: &[
            (
                "--wake-portal",
                "If the portal is not running, ask D-Bus to start it, and record that the \
                 instrument did and how long it took.",
            ),
            (
                "--wake-services",
                "The same, under the name that covers every service started on demand. This \
                 command reads only the portal, so here it does what --wake-portal does.",
            ),
        ],
        examples: &[
            "dsisee portal diagnose",
            "dsisee --json portal diagnose",
            "dsisee portal diagnose --wake-portal",
        ],
        needs: "The session bus.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Runs the portal dissector once and prints from its records. Recorded: whether \
                org.freedesktop.portal.Desktop has an owner and which connection that is, and \
                when it has none, whether D-Bus lists the name as activatable. The portal is \
                normally started on demand by its first caller, so a session nothing has used \
                the portal in shows it as not running; the output says so and names the flag. \
                By default nothing is started. With --wake-portal, or --wake-services, which \
                is the same flag under the name that covers every service started on demand, \
                a portal that is not running \
                is started through org.freedesktop.DBus.StartServiceByName: The state as found \
                is recorded first, then the request as an operation of the instrument with the \
                time it was sent and the time D-Bus answered, then the state afterwards, and \
                the text output says that the instrument woke the portal and how long that \
                took. The record names the flag that was given. The portal and, with \
                --wake-services, a desktop's display configuration service are the only \
                things a dsisee command that reads ever starts, and only when told to. \
                Also recorded: every \
                interface the portal object exports, taken from its introspection, with the \
                version property of each org.freedesktop.portal interface as read; the backends \
                found, each marked with where it was found, either an owned bus name starting \
                with org.freedesktop.impl.portal. or a .portal file (from XDG_DESKTOP_PORTAL_DIR \
                when set, otherwise xdg-desktop-portal/portals under the user and system data \
                directories), with the file's DBusName, Interfaces and UseIn; and every property \
                of RemoteDesktop, ScreenCast and InputCapture where the portal exports them, for \
                example AvailableDeviceTypes, AvailableSourceTypes and AvailableCursorModes. \
                Those three and InputCapture's SupportedCapabilities are sets of bits: Each is \
                recorded as the number read and, beside it, the names the portal's interface \
                gives the bits that are set, and the text output shows the names after the \
                number; a set bit with no name is shown as that and never given one. A \
                value that could not be read is recorded as not read with the reason, never as \
                zero. Which backend serves which interface is not worked out. ConnectToEIS is \
                not called: the report states the RemoteDesktop version and the version the \
                method was added in. No session is created, so no dialog appears. The JSON \
                output is the capture (the records under a header naming the clock) with a \
                summary of counts. A session bus that cannot be reached exits 1.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "portal probe",
        aliases: &[],
        category: Category::Portal,
        summary: "Record the portal, then watch its bus names change owner",
        syntax: "portal probe [--duration <seconds>] [--wake-portal | --wake-services] [--soak <duration>] [--soak-cap <size>] [--soak-progress <duration>] [--out <file>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to watch (default: 15).",
            ),
            (
                "--wake-portal",
                "If the portal is not running, ask D-Bus to start it, and record that the \
                 instrument did and how long it took.",
            ),
            (
                "--wake-services",
                "The same, under the name that covers every service started on demand. This \
                 command reads only the portal, so here it does what --wake-portal does.",
            ),
            (
                "--soak <duration>",
                "A long run: Record for this long (as 90s, 30m or 2h) in the place of \
                 --duration, and write the capture to --out as a stream while the run goes. \
                 Needs --out.",
            ),
            (
                "--soak-cap <size>",
                "With --soak: End the run when its file reaches this size, as 500M or 4G in \
                 powers of 1024 (default: 4G; 0 for no cap).",
            ),
            (
                "--soak-progress <duration>",
                "With --soak: Say on standard error how far the run is, this often (default: \
                 60s; 0 for never). Nothing is said with --json.",
            ),
        ],
        examples: &[
            "dsisee portal probe",
            "dsisee portal probe --duration 120",
            "dsisee portal probe --soak 8h --out portal-watch.jsonl",
        ],
        needs: "The session bus.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The same dissector as `portal diagnose`, run with a duration. It subscribes to \
                NameOwnerChanged, records the present state as `portal diagnose` does, and then \
                until the duration ends records every change of owner for a name that starts \
                with org.freedesktop.portal., org.freedesktop.impl.portal., org.gnome.Mutter., \
                org.gnome.Shell or org.kde.KWin, with the name and the old and new owner as \
                sent. A portal or backend that restarts shows up as a name losing and regaining \
                its owner. It watches bus names only: it creates no portal session and does not \
                see a session's own signals. The duration is the window asked for and does not \
                count against the global --timeout. A watch that the limit, Ctrl-C or a \
                termination signal ends writes the capture of what it had seen. With --soak the run lasts as long as --soak says and its capture is written to --out as a stream (one line of JSON for the header, one for each record as it is handed over, and one that closes it; docs/reference/capture-format.md), so that the command holds one record at a time and a 64 KiB buffer in front of the file that is flushed after every hand-over. A run that is killed leaves the file without its closing line, which every reader accepts and says. The machine's state is recorded at the start and at the end as machine_state, as it is by every command that records for a window (`dsisee --help` says what it holds). The run ends itself when the file reaches --soak-cap, with the closing line written, cut_short_by size_cap and exit code 1. In place of the command's summary it prints how the run ended and how many records of each member were written, since the records are in the file and not in memory; `dsitell timing <file> --series <figure>` and `dsitell health <file>` read it.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "pipewire diagnose",
        aliases: &[],
        category: Category::PipeWire,
        summary: "Record the PipeWire object graph from pw-dump",
        syntax: "pipewire diagnose",
        args: &[],
        examples: &[
            "dsisee pipewire diagnose",
            "dsisee --json pipewire diagnose",
        ],
        needs: "The pw-dump program (PipeWire's tools) and a running PipeWire daemon.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Runs pw-dump and records each object it prints, verbatim: id, type, \
                permissions, info, properties and parameters, under the dump's own field names. \
                The daemon's version is recorded from info.version of the core object, or as \
                not read when the dump has none. The text output gives the version, the object \
                count and each node's id, name, media class, state and port counts, and lists \
                first the nodes whose media.class contains \"Video\". That list is a filter on a \
                recorded field and says nothing about whether a capture is running. Formats and \
                modifiers are in the records (info.params) and are not summarized. The JSON \
                output is the capture with that summary. The core object holds the user and \
                host name and client objects hold process ids: review the JSON before sharing \
                it. Three failures are told apart and all exit 1: pw-dump is not installed (not \
                available), pw-dump exited with an error, which is what happens when no daemon \
                is running (failed, with its exit status and message), and pw-dump printed \
                something that is not a JSON array (failed). One malformed shape is read \
                around: Values that stand in an object with no key, which pw-dump 1.4.9 prints \
                after an empty Tag parameter. They are left out, the rest of the graph is \
                recorded as printed, and a dump_malformed record gives the parser's error and \
                each skipped value with its line and object; the text output shows the same.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "pipewire probe",
        aliases: &[],
        category: Category::PipeWire,
        summary: "Record pw-profiler output and summarize driver cycle timing",
        syntax: "pipewire probe [--duration <seconds>]",
        args: &[(
            "-d, --duration <seconds>",
            "How long to collect profiler output (default: 15).",
        )],
        examples: &[
            "dsisee pipewire probe",
            "dsisee --json pipewire probe --duration 60",
        ],
        needs: "The pw-profiler program (PipeWire's tools) and a graph that is running, for \
                example an active screen cast.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Asks pw-profiler for its usage, then starts `pw-profiler -J`, reads its output \
                until the duration ends, and stops it. A profiler whose usage lists no -J \
                (PipeWire 1.0.5 is one) is reported as not available, with the PipeWire version \
                it gives, and exits 1: Its only other output is a log file, which is not read. Every object it prints becomes a record, however many lines the object \
                spans: info, clock, driver and follower entries, each verbatim. The times inside \
                (prev, signal, awake, finish, nsec, next_nsec) are the daemon's own and are kept \
                as the record's stamps, apart from the instrument's arrival time, which only \
                says when the text left the pipe. The summary is computed from those stamps for \
                the driver with the most cycles: the interval between its signals as count, \
                minimum, median, 95th and 99th percentile, maximum and jitter (the standard \
                deviation); estimated_cycles_per_second, which is one second divided by the \
                median interval, an estimate and a cycle rate of the graph, not a frame rate; \
                and each interval longer than three times the median, listed as a gap. For the \
                follower seen most often it gives the distributions of signal-to-awake and \
                awake-to-finish time. The xrun count is the profiler's own counter. It does not \
                select a stream. With no driver cycle the command exits 1. The duration is the \
                window asked for and does not count against the global --timeout.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "wayland diagnose",
        aliases: &[],
        category: Category::Compositor,
        summary: "Record the compositor's process and version, with each fact's source",
        syntax: "wayland diagnose",
        args: &[],
        examples: &["dsisee wayland diagnose", "dsisee --json wayland diagnose"],
        needs: "Nothing in particular. A Wayland socket for the compositor's process, and the \
                compositor's own programs on PATH for its version.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Runs the compositor identity dissector and prints its records. Recorded, each \
                with its source: XDG_CURRENT_DESKTOP, XDG_SESSION_TYPE and WAYLAND_DISPLAY, \
                which are what the session was told and not observations of the compositor; the \
                process that owns the Wayland socket, which the kernel names (SO_PEERCRED on the \
                socket, then /proc/<pid>/comm and /proc/<pid>/exe); and the version, from what \
                that compositor provides. The version commands are: gnome-shell --version \
                (Mutter); kwin_wayland --version (KWin); swaymsg -t get_version, then sway \
                --version; hyprctl version -j, then Hyprland --version; niri msg version, then \
                niri --version; wayfire --version; cosmic-comp --version; labwc --version. A \
                control program (swaymsg, hyprctl, niri msg) asks the running compositor; a \
                --version flag answers for the installed program, and the record says which. \
                Every command tried is recorded with its raw output, or with why it gave none. \
                swaymsg and hyprctl answer with a JSON document, and the record also holds the \
                members of it that state the version. \
                The process name selects the commands; XDG_CURRENT_DESKTOP is used only when no \
                process was identified, and the record says so. A wrapper's naming is undone \
                first: a leading dot and a -wrapped suffix are taken off, as NixOS names \
                programs, and when the kernel's 15-character process name is cut short the file \
                name of the executable is used, or, if that cannot be read, the known program \
                whose name begins that way. The record then says what was matched and how. Nothing is filled in: a fact \
                that could not be read is recorded as not read with the reason, no version is \
                parsed out of the output, and a compositor outside those eight gets no version. \
                The libei version and the assumed support level that this command used to \
                print are in `eis diagnose`.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "wayland protocols",
        aliases: &[],
        category: Category::Compositor,
        summary: "Record the Wayland globals, then sort them by a built-in table",
        syntax: "wayland protocols",
        args: &[],
        examples: &[
            "dsisee wayland protocols",
            "dsisee --json wayland protocols",
        ],
        needs: "A Wayland session (WAYLAND_DISPLAY).",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Connects to the Wayland display itself and reads the registry: one record per \
                global, with the interface name and version exactly as advertised. No other \
                program is run. The text output lists every global and then an interpretation, \
                marked as one: a built-in table of 32 interfaces sorts the globals by what they \
                are for (screen capture, input, clipboard, outputs, window list, session, \
                buffers and timing) and names the family each belongs to (core or stable, \
                wayland-protocols staging or unstable, wlr-protocols, KDE Plasma, or published \
                on its own). Table entries that are not advertised are listed as not advertised, \
                with their family, and are not called missing: GNOME and KDE capture through \
                the portal and PipeWire, so a capture protocol that is absent there is how the \
                desktop works. The table ranks nothing. In JSON the classification is under \
                summary.classification, beside the records. With no Wayland display the command \
                exits 1.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "session logind",
        aliases: &[],
        category: Category::Session,
        summary: "Record each login session's state as a snapshot",
        syntax: "session logind",
        args: &[],
        examples: &["dsisee session logind", "dsisee --json session logind"],
        needs: "The system bus and systemd-logind.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Calls ListSessions on org.freedesktop.login1 and reads Active, State, IdleHint, \
                LockedHint, Type and Class for each session. Each session becomes one snapshot \
                record. logind gives no timestamp, so the only time on a record is when the \
                instrument read it. A property that can't be read is recorded as not read, with the reason, \
                in the place of its value. \
                The records hold user names, user ids, session ids and object paths: review the \
                JSON before sharing it. Lock, idle and sleep signals are not watched.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "session remote-desktop",
        aliases: &[],
        category: Category::Session,
        summary: "Read the draft interface for remote desktop servers from the session bus",
        syntax: "session remote-desktop [--out <file>]",
        args: &[("--out <file>", "Also write the capture to this file.")],
        examples: &[
            "dsisee session remote-desktop",
            "dsisee --json session remote-desktop --out interface.json",
        ],
        needs: "The session bus. No portal, no compositor and no remote desktop service.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Reads what the session bus shows of org.freedesktop.RemoteDesktop1, a common \
                D-Bus interface for remote desktop servers that was proposed in June 2026 and \
                is an open draft, not merged. Its definition was read on 2026-11-27 from \
                https://gitlab.freedesktop.org/xdg/xdg-specs/-/merge_requests/115 at commit \
                48b6522604c7, and from two implementations of it. The draft's text names the \
                bus name org.freedesktop.RemoteDesktop and the implementations own \
                org.freedesktop.RemoteDesktop1, on the session bus; the command looks up both, \
                and every owned name that starts with the second, and records for each whether \
                it has an owner and, when it has none, whether the bus could start a service \
                for it. A name with no owner is never called, so nothing is started. For a \
                name with an owner it introspects /org/freedesktop/RemoteDesktop1 and the \
                objects below it, at most three levels down and 32 objects, and records each \
                object's interfaces and child nodes, each interface with every method, \
                property and signal as the object's own introspection document declares them, \
                and the properties of each interface that has any, as GetAll returned them or \
                not read with the reason. No member is taken from a table: The draft and its \
                implementations differ, so the record is what the service says of itself. It \
                also records XDG_SESSION_DESKTOP, and from each .desktop file under \
                wayland-sessions and xsessions in the data directories the key \
                X-RemoteDesktop1-Supported, which the draft says a session that implements it \
                sets. No method of the interface is called: CreateSession would create a \
                remote desktop session and may end another, and this command changes nothing. \
                The Session, Monitor and Clipboard interfaces are on objects that exist only \
                while a remote desktop service holds a session, so they are recorded when such \
                an object is there and their absence says only that none was. The summary then \
                compares what is exported with the draft as it was read, member by member, and \
                says so with the draft's address, commit and date: A difference says which \
                revision a service follows and is no fault of the service. On a desktop that \
                does not implement the draft the command records two names with no owner and \
                exits 0. It exits 1 when the \
                session bus cannot be reached.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "input routes",
        aliases: &[],
        category: Category::Input,
        summary: "Say which input routes this desktop advertises, in both directions",
        syntax: "input routes [--out <file>]",
        args: &[("--out <file>", "Also write the capture to this file.")],
        examples: &["dsisee input routes", "dsisee --json input routes"],
        needs: "Nothing in particular. A Wayland display for the wlroots route and the session \
                bus for the two portal routes; a route whose source is not there is reported \
                as not examined.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Runs four dissectors and prints the input part of the health summary of their \
                capture, which is what `dsitell health` says of the same records. The kernel \
                input dissector records /dev/uinput (whether it exists, its owner and mode, \
                read with stat and never opened), who the instrument runs as, and each device \
                of /proc/bus/input/devices with whether it is virtual. The registry dissector \
                gives the globals, among them zwp_virtual_keyboard_manager_v1 and \
                zwlr_virtual_pointer_manager_v1 with their versions. The portal dissector gives \
                the interfaces, among them RemoteDesktop and InputCapture with their versions; \
                it starts no portal, so a portal that is not running is reported as that. The \
                libei install dissector gives what of libei is installed. Four routes are \
                reported: libei through the RemoteDesktop portal, the wlroots virtual keyboard \
                and pointer, the kernel's uinput, and the InputCapture portal for input toward \
                a program. Each is present, absent or not examined here, with the records it \
                rests on; none can be working, because this command sends and captures \
                nothing. Each route that is there also says what it has for touch, in a line \
                that begins with touch: The libei route whether the portal lists the touchscreen \
                among the device types a session may select (AvailableDeviceTypes), which is as \
                far as can be read without a session; the wlroots route that it has none, since \
                neither of its protocols sends a touch; and the kernel route that a touch goes \
                through a multitouch device the helper creates. Whether the user may open /dev/uinput is worked out from the node's \
                mode bits and says so: Access control lists are not read.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "input")]
    CommandDoc {
        name: "input witness",
        aliases: &[],
        category: Category::Input,
        summary: "Open a window and record the input events delivered to it",
        syntax: "input witness [--duration <seconds>] [--fullscreen] [--max-events <n>] \
                 [--markers] [--out <file>] [--soak <duration>] [--soak-cap <size>] [--soak-progress <duration>] [--output <name>] [--wait-focus <duration>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long the window stays open and records (default: 20). It is the window \
                 asked for and does not count against the global --timeout.",
            ),
            (
                "--fullscreen",
                "Ask the compositor to make the window fill an output, so that an absolute \
                 position lands in it.",
            ),
            (
                "--max-events <n>",
                "Stop after this many input events (default: 5000).",
            ),
            (
                "--markers",
                "Answer each input event with a frame that carries a screen marker, which a \
                 capture taken with --read-markers reads back: The watching half of `dsitell \
                 glass`.",
            ),
            ("--out <file>", "Also write the capture to this file."),
            (
                "--soak <duration>",
                "A long run: Record for this long (as 90s, 30m or 2h) in the place of \
                 --duration, and write the capture to --out as a stream while the run goes. \
                 Needs --out.",
            ),
            (
                "--soak-cap <size>",
                "With --soak: End the run when its file reaches this size, as 500M or 4G in \
                 powers of 1024 (default: 4G; 0 for no cap).",
            ),
            (
                "--soak-progress <duration>",
                "With --soak: Say on standard error how far the run is, this often (default: \
                 60s; 0 for never). Nothing is said with --json.",
            ),
            (
                "-o, --output <name>",
                "Make the window fill this output, by the name wl_output gives it. A name no \
                 output has ends the command as not available, with the names there are.",
            ),
            (
                "--wait-focus <duration>",
                "Wait this long at most, as 30s or 2m, for the window to be given the keyboard focus before --duration starts to count. The wait is recorded as focus_waited, with its own two stamps and whether the focus came.",
            ),
        ],
        examples: &[
            "dsisee input witness --markers --duration 60 --out witness.json",
            "dsisee input witness --duration 60 --out witness.json",
            "dsisee input witness --fullscreen --out witness.json",
            "dsitell loop inject.json witness.json",
            "dsisee input witness --markers --soak 1h --out witness.jsonl",
            "dsisee input witness --output HDMI-A-1 --markers --out witness.json",
            "dsisee input witness --wait-focus 60s --duration 20 --out witness.json",
        ],
        needs: "A Wayland display with wl_compositor, wl_shm, xdg_wm_base and wl_seat, which \
                every desktop compositor has. Built with the input feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The watching half of the closed loop. It opens one ordinary window, titled \
                `dsisee input witness`, and records every wl_keyboard, wl_pointer and wl_touch \
                event the compositor delivers to it (key, button, motion and axis; touch_down, \
                touch_motion and touch_up, each with the id the compositor gave the touch point, \
                where the seat says it has a touch device, with touch_frame, touch_cancel, and \
                touch_shape and touch_orientation when a compositor sends them. A seat has the \
                touch capability for as long as there is a touch device, so it comes and goes \
                while the window is open, as with each device `dsido kernel inject` makes and \
                removes: The witness asks the seat for its keyboard, its pointer and wl_touch \
                each time the seat says it has one, and gives the object back when the seat \
                says it has none, since the protocol has a compositor send no event on an \
                object asked for before the capability last came. Every seat_capabilities \
                record holds what the seat gained and lost against its word before (gained, \
                lost), and every seat_device record what the witness then asked for or gave \
                back (device, change as bound or released, request), with when the seat said \
                so and when the request was made (observed, requested). A witness of a build \
                from before 2026-11-28 asked once and kept the object, and saw nothing of a \
                touch through a second device), each with the \
                time the event carries (the compositor's clock, in milliseconds with no fixed \
                start) and the instrument's arrival time, and beside them enter and leave, the \
                modifier state, and the keymap as a file descriptor that is handed over and \
                not read. It injects nothing. A window receives keys only while it has the \
                keyboard focus and pointer events only while the pointer is over it. Whether it \
                was ever in a state to receive anything is recorded: Each configure with the \
                states the compositor gave the window (activated among them), the outputs its \
                surface entered and left, and the keyboard focus coming and going. The summary \
                says when the first configure came, whether the surface entered an output and \
                whether the window was ever activated, and has a line of its own for a window \
                that never got the keyboard focus, as one that a permission dialog covers does \
                not. A window still without the focus three seconds after it opened is \
                recorded as focus_awaited, and a line on standard error says so while there is \
                time to click it. After an event the window answers \
                as a client would, by committing a buffer of the other of two colors; the \
                commit, its frame callback and, where the compositor offers wp_presentation, \
                the feedback that says when the frame was presented are recorded. The \
                presented time is on the clock the compositor names (clock_id), kept as that; \
                `dsitell` sets it against an arrival only when that id is the clock id the \
                capture's header records for the instrument's own stamps. With --markers the answering \
                frame carries a screen marker in the window's top left corner in place of \
                the other color: A block of 9 by 9 black and white cells of 24 pixels each \
                that encodes the commit's number (`dsido help screen animate` describes the \
                encoding), and each commit record holds that number as marker. The window \
                still changes nothing but itself and still paints only in answer to an event \
                delivered to it, as any client's window does; what it paints changes, not \
                when. A capture taken meanwhile with `dsisee capture probe --read-markers` \
                then finds the number in the buffer that shows the frame, and `dsitell glass` \
                given the injection, this capture and that one follows each input event to \
                the pixels that changed for it. One commit is in flight at a time, so events \
                that arrive faster than frames go out share an answering frame. Keep the \
                pointer off the marker while a capture reads it. Run `dsido <route> inject` while \
                the window is open, each with --out, and give both files to `dsitell loop`, \
                which pairs each step with its event when both captures name one machine and \
                one boot. The window closes when the duration ends, when it is closed, or at \
                the event limit. When the global --timeout, Ctrl-C or a termination signal \
                ends the command first, the capture of what was recorded until then is still \
                written, with the dissector marked cut_short_by, and the command exits 2, 130 \
                or 143. With --soak the run lasts as long as --soak says and its capture is written to --out as a stream (one line of JSON for the header, one for each record as it is handed over, and one that closes it; docs/reference/capture-format.md), so that the command holds the records of at most a quarter second of events and a 64 KiB buffer in front of the file that is flushed after every hand-over. A run that is killed leaves the file without its closing line, which every reader accepts and says. The machine's state is recorded at the start and at the end as machine_state, as it is by every command that records for a window (`dsisee --help` says what it holds). The run ends itself when the file reaches --soak-cap, with the closing line written, cut_short_by size_cap and exit code 1. In place of the command's summary it prints how the run ended and how many records of each member were written, since the records are in the file and not in memory; `dsitell timing <file> --series <figure>` and `dsitell health <file>` read it. A long run has no limit on input events unless --max-events names one. With --output the window is made fullscreen on the output of that name: A client cannot place a window any other way, since an output is named only in the request for fullscreen. The outputs' names are read with one round trip before the window is mapped, the placement is recorded as placed_on_output with the output's name and global, and window_requested holds the name asked for. A compositor decides which window has the keyboard focus, and one that has just shown a permission dialog may leave it where it was, so three things are done about it. The witness asks to be activated through xdg_activation_v1 where the compositor advertises it: With the token of the environment (XDG_ACTIVATION_TOKEN) when the program that started it left one, which is the proper request, and otherwise with a token it asks for itself with its surface and application identifier and no serial, since a serial is of an input event and the window has had none. What a compositor does with such a token is its own to decide, the focus, a raise or a mark that the window wants attention, and the keyboard_enter record or its absence says which; a token's text is never recorded, only its length (activation_token_requested, activation_requested, or activation_not_requested with the reason). With --wait-focus the command waits for the focus before --duration starts to count, so the window is not spent on a wait for a click, and records focus_waited with when the wait began, when it ended and whether the focus arrived; a wait that ends with no focus says so and the window goes on recording. And while it runs the witness leaves a note of whether it has the keyboard focus in a file under XDG_RUNTIME_DIR/lamco-dsi-tools, written anew on every keyboard_enter and keyboard_leave and removed at the end (focus_announced says whether it could be written), which is what `dsido <route> inject --wait-witness` reads. The note is the one thing the command writes beside its capture; it changes nothing of the desktop.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "eis")]
    CommandDoc {
        name: "input capture",
        aliases: &[],
        category: Category::Input,
        summary: "Open an InputCapture portal session and record what the portal reports",
        syntax: "input capture [--duration <seconds>] [--capabilities <list>] \
                 [--dialog-timeout <seconds>] [--out <file>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to keep the session and record its signals (default: 0, which ends \
                 it once the barriers are set).",
            ),
            (
                "--capabilities <list>",
                "The kinds of input to ask for, of keyboard, pointer and touchscreen, \
                 separated by commas (default: keyboard,pointer).",
            ),
            (
                "--dialog-timeout <seconds>",
                "Longest wait for the permission dialog to be answered (default: 120; 0 for no \
                 limit).",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsisee input capture",
            "dsisee input capture --duration 20 --out input-capture.json",
            "dsisee --json input capture --capabilities pointer",
        ],
        needs: "The session bus, a portal that exports InputCapture (GNOME and KDE do; wlroots \
                compositors do not), and a person at the desktop to approve the dialog. Built \
                with the eis feature.",
        permission_dialog: true,
        needs_privilege: false,
        side_effects: false,
        notes: "A portal that is not running is started for this command: It looks first, \
                records what it found as frontend_before, asks D-Bus to start the portal as a \
                step of its own (activate_portal, apart from connect_portal), and says so in \
                its output. It then opens an InputCapture session as a first-time caller would \
                and records what the portal reports: The interface version; the capabilities \
                it supports, those asked for and those granted; the zones, which are the \
                rectangles of the desktop a barrier may be on; and its answer to a barrier on \
                each of the four edges of every zone, each recorded as accepted or not, since \
                an edge two zones share is not a place for one. Each step is an operation with \
                a start and an end. The step a person answers is marked: In version 1 of the \
                interface that is CreateSession, and from version 2 it is Start. The session \
                is not enabled, so no barrier captures anything and the desktop's input is \
                untouched; ZonesChanged, Disabled and the session closing are recorded for the \
                duration. Enabling a session changes how the machine behaves, so it is `dsido \
                input-capture enable` that does it. The wait for the dialog is bounded by \
                --dialog-timeout and does not count against the global --timeout. The session \
                is closed before the command returns.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "eis diagnose",
        aliases: &[],
        category: Category::Input,
        summary: "Record what of libei is installed and which compositor is running",
        syntax: "eis diagnose [--format <text|json>]",
        args: &[(
            "-f, --format <text|json>",
            "Output format (default: text). `--format json` is the same as the global --json.",
        )],
        examples: &["dsisee eis diagnose", "dsisee --json eis diagnose"],
        needs: "Nothing in particular. pkg-config for the development package version.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Runs two dissectors and prints their records. The libei install dissector \
                records, for libei and libeis each: the development package version from \
                `pkg-config --modversion`, labeled as such, since it says what is installed for \
                building and not what a compositor has loaded; and each runtime library file \
                found by name in the library directories, with the soname version and, where \
                the file name has it, the full version. A library not found is recorded with \
                the directories searched. The compositor identity dissector adds the records \
                `wayland diagnose` prints. Last comes a support level that is assumed from a \
                built-in table keyed on the compositor's name and is printed with those words: \
                KWin full, with no basis found in this repository's documents, which the output \
                says; Mutter's entry is withdrawn, with the reason, because it rested on \
                captures in which this instrument ended the session itself; no entry for any \
                other. It is not an \
                observation. Nothing is connected to and nothing is tested: `eis probe` \
                observes what the machine does.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "eis")]
    CommandDoc {
        name: "eis probe",
        aliases: &[],
        category: Category::Input,
        summary: "Open a libei connection through the portal and report its life",
        syntax: "eis probe [--duration <seconds>] [--dialog-timeout <seconds>] [--persist <mode>] [--restore-token <file>] [--format <text|json>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to keep the connection open after the handshake (default: 15).",
            ),
            (
                "--dialog-timeout <seconds>",
                "Longest wait for the permission dialog to be answered (default: 120; 0 for no \
                 limit).",
            ),
            (
                "--persist <none|transient|permanent>",
                "Portal session: Ask the portal to keep the permission, for as long as this \
                 program runs (transient) or until it is revoked (permanent), which has it \
                 answer Start with a restore token. Needs --restore-token. Default: none.",
            ),
            (
                "--restore-token <file>",
                "Portal session: The file a restore token is kept in. A token it holds is sent \
                 with the session, and a token the portal answers with is written to it, mode \
                 0600. A capture never holds a token's text, only its length and its SHA-256.",
            ),
            (
                "-f, --format <text|json>",
                "Output format (default: text). `--format json` is the same as the global --json.",
            ),
        ],
        examples: &[
            "dsisee eis probe",
            "dsisee --json eis probe --duration 45",
            "dsisee eis probe --persist permanent --restore-token rd.token --out first.json",
            "dsisee eis probe --persist permanent --restore-token rd.token --out restored.json",
        ],
        needs: "The session bus, a portal whose RemoteDesktop interface is version 2 or later, \
                a compositor that supports ConnectToEIS, and a person at the desktop to approve \
                the dialog. Built with the eis feature.",
        permission_dialog: true,
        needs_privilege: false,
        side_effects: false,
        notes: "A portal that is not running is started for this command: It looks first, records what it \
                found as frontend_before, asks D-Bus to start the portal as a step of its own \
                (activate_portal, apart from connect_portal), and says so in its output. Runs the libei dissector for the duration and reports from its records; \
                `eis observe` prints the same records without the summary. The dissector \
                creates a RemoteDesktop portal session for keyboard and pointer, starts it \
                (which shows the dialog), calls ConnectToEIS and completes the libei handshake \
                as a sender. It binds every capability a seat offers, so that the compositor \
                creates its devices. A device announced at version 3 or later of ei_device \
                is resumed by a compositor on libeis only after the client has answered its \
                done with the ready request, so the dissector sends that request for each \
                such device and records that it did, as device_ready_sent, with the device's \
                ei_device_version and two stamps, requested and sent; device_added holds the \
                version too. It sends nothing else: no input is injected. The report \
                gives the portal's interface version; each step of opening the connection with \
                its length, the step that waited for a person marked and kept apart; the \
                seats announced; the devices announced, with their type and interfaces; how \
                many were resumed; for how many ready was sent, or why it was not (the \
                devices were at an earlier version, or the capture is of an earlier build); \
                how long after the handshake the first seat, the first \
                device and the first resume each came; and the number of libei events \
                received. It says which of four things the connection came to, as `reached` \
                in the JSON summary: Closed; open with no seat announced in the window \
                (no_seat); a seat announced and no device resumed (seat_and_no_resume); or a \
                device resumed (device_resumed). The second and third are not the same: With \
                no seat there is nothing a device could be announced on, and a compositor may \
                hand the seat out later or to one libei client at a time. If the connection closed, it says how it \
                was observed (the compositor's disconnected event, or the socket ending: \
                end_of_stream, stream_error, or portal_session_closed when the portal session's \
                Closed signal arrived) and how many milliseconds \
                that was after the handshake and after the last device event. It names no \
                cause and no compositor. If it did not close, it says the connection was still \
                open when the window ended. Two limits apply. --dialog-timeout bounds the wait \
                for a person and ends the command with exit code 2 when it runs out. The global \
                --timeout (30 seconds by default) bounds everything else, and counts neither \
                the dialog wait nor the --duration window. A declined dialog is reported as \
                refused. With --persist the session asks the portal to keep the permission (persist_mode 1 \
                for transient, 2 for permanent), and the restore token Start then answers with is \
                written to the --restore-token file, mode 0600; without a file --persist is a \
                usage error, since a capture never holds a token's text. With a file that holds \
                a token, the token is sent, and is used up by being sent whether or not the \
                portal takes it. The request's record (devices_requested) holds persist_mode, \
                restore_token_sent, and the token's length and SHA-256; restore_token_issued \
                holds whether Start answered with a new one, its length and hash, whether it is \
                the one that was sent, and whether it was stored. The instrument cannot see a \
                dialog, so whether one was skipped is judged from how long Start took: Under \
                one second is read as no dialog. That threshold is an assumption of this tool \
                and is said to be one wherever the judgment is printed; a Start that was not \
                answered before --dialog-timeout, or was cancelled, is read as a dialog without \
                it (findings PORTAL-009 and PORTAL-010). `dsitell timing` lists such a Start as \
                start_with_token, apart from a start that went through the dialog. The JSON output is \
                the capture with the summary beside the records.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "eis")]
    CommandDoc {
        name: "eis observe",
        aliases: &[],
        category: Category::Input,
        summary: "Record every libei event from a portal connection",
        syntax: "eis observe [--duration <seconds>] [--dialog-timeout <seconds>] [--persist <mode>] [--restore-token <file>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to record after the handshake (default: 5).",
            ),
            (
                "--dialog-timeout <seconds>",
                "Longest wait for the permission dialog to be answered (default: 120; 0 for no \
                 limit).",
            ),
            (
                "--persist <none|transient|permanent>",
                "Portal session: Ask the portal to keep the permission, for as long as this \
                 program runs (transient) or until it is revoked (permanent), which has it \
                 answer Start with a restore token. Needs --restore-token. Default: none.",
            ),
            (
                "--restore-token <file>",
                "Portal session: The file a restore token is kept in. A token it holds is sent \
                 with the session, and a token the portal answers with is written to it, mode \
                 0600. A capture never holds a token's text, only its length and its SHA-256.",
            ),
        ],
        examples: &[
            "dsisee eis observe",
            "dsisee --json eis observe --duration 60",
            "dsisee eis observe --persist transient --restore-token rd.token",
        ],
        needs: "The session bus, a portal whose RemoteDesktop interface is version 2 or later, \
                a compositor that supports ConnectToEIS, and a person at the desktop to approve \
                the dialog. Built with the eis feature.",
        permission_dialog: true,
        needs_privilege: false,
        side_effects: false,
        notes: "A portal that is not running is started for this command: It looks first, records what it \
                found as frontend_before, asks D-Bus to start the portal as a step of its own \
                (activate_portal, apart from connect_portal), and says so in its output. Opens the same portal session and libei connection as `eis probe`, then turns \
                every event into a record: seats and devices appearing and going, pauses, \
                resumes with their serial, modifiers and disconnection. The socket ending \
                without a disconnect event is recorded as stream_closed, and so is the portal \
                session's Closed signal, which is subscribed to once the connection is open; \
                a subscription that fails is recorded as closed_signal_watch and the watch \
                goes on. When the watch ends the portal session is closed, and a Close that \
                goes wrong is recorded as session_close. An event it has no \
                model for is recorded as unknown_event with its text, not dropped. A device \
                announced at version 3 or later of ei_device is sent the ready request its \
                done asks of a client, which is recorded as device_ready_sent with two \
                stamps, requested and sent. Each step of \
                opening the connection is recorded as an operation of the instrument with two \
                stamps, its start and its end; the step named portal_start is the wait for the \
                dialog and is marked awaits_person. The interface version the portal reported \
                is a record too. Binding the seat's capabilities is something the instrument \
                does, so it is recorded as an operation of the instrument. libei events carry \
                no time of their own here, so each has the instrument's arrival time only. \
                Nothing is injected. The text output counts records by kind and says how long \
                the dialog took; the JSON output is the capture. The wait for the dialog is \
                bounded by --dialog-timeout and does not count against the global --timeout. \
                `observe --allow-dialogs` runs the same dissector for 5 seconds. When the wait \
                for the dialog begins, a line on standard error says so and that the dialog may \
                have opened behind other windows; it is left out with --json. What SelectDevices \
                was sent is a record of its own, devices_requested, before the step. With --persist the session asks the portal to keep the permission (persist_mode 1 \
                for transient, 2 for permanent), and the restore token Start then answers with is \
                written to the --restore-token file, mode 0600; without a file --persist is a \
                usage error, since a capture never holds a token's text. With a file that holds \
                a token, the token is sent, and is used up by being sent whether or not the \
                portal takes it. The request's record (devices_requested) holds persist_mode, \
                restore_token_sent, and the token's length and SHA-256; restore_token_issued \
                holds whether Start answered with a new one, its length and hash, whether it is \
                the one that was sent, and whether it was stored. The instrument cannot see a \
                dialog, so whether one was skipped is judged from how long Start took: Under \
                one second is read as no dialog. That threshold is an assumption of this tool \
                and is said to be one wherever the judgment is printed; a Start that was not \
                answered before --dialog-timeout, or was cancelled, is read as a dialog without \
                it (findings PORTAL-009 and PORTAL-010). `dsitell timing` lists such a Start as \
                start_with_token, apart from a start that went through the dialog.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "capture")]
    CommandDoc {
        name: "capture probe",
        aliases: &[],
        category: Category::Capture,
        summary: "Capture frames and summarize their timing, with gaps",
        syntax: "capture probe [--duration <seconds>] [--output <name>] [--route <route>] [--allow-dialogs] [--source-types <types>] [--session <kind>] [--persist <mode>] [--restore-token <file>] [--read-markers] [--memory-buffers] [--no-dmabuf-map] [--modifiers <auto|linear|all|LIST>] [--pixel-formats <LIST>] [--hold-buffers <N|all>] [--hold-for <duration>] [--window [<name>]] [--cursor]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to capture frames (default: 10).",
            ),
            (
                "-o, --output <name>",
                "The output to capture, by the name wl_output gives it (for example DP-1). \
                 Default: The first output the compositor advertises. Not for the portal route.",
            ),
            (
                "--route <auto|ext-image-copy|wlr-screencopy|portal>",
                "The capture route to use. Default: auto, the Wayland capture protocol the \
                 compositor advertises, ext-image-copy-capture when it advertises both, and \
                 the ScreenCast portal when it advertises neither and --allow-dialogs is given.",
            ),
            (
                "--allow-dialogs",
                "Let --route auto take the portal route, which shows a permission dialog.",
            ),
            (
                "--dialog-timeout <seconds>",
                "Portal route: Longest wait for the dialog to be answered (default: 120; 0 for \
                 no limit).",
            ),
            (
                "--source-types <monitor|window|virtual>[,...]",
                "Portal route: The kinds of source the dialog may offer (default: monitor). \
                 `virtual` asks the desktop for a virtual monitor, and has the wl_output \
                 globals watched while the session lives.",
            ),
            (
                "--cursor-mode <hidden|embedded|metadata>",
                "Portal route: How the cursor appears in the stream (default: embedded). With \
                 metadata the cursor comes beside the frames, and its position updates and the \
                 changes of its image are counted and timed; of the image only its size, \
                 hotspot, length and SHA-256 are kept.",
            ),
            (
                "--session <screen-cast|remote-desktop>",
                "Portal route: The kind of session the streams are asked for on. screen-cast \
                 (default) is a ScreenCast session. remote-desktop is one RemoteDesktop session \
                 with the keyboard and the pointer selected and the sources selected on it, \
                 which is what a remote desktop server opens.",
            ),
            (
                "--persist <none|transient|permanent>",
                "Portal session: Ask the portal to keep the permission, for as long as this \
                 program runs (transient) or until it is revoked (permanent), which has it \
                 answer Start with a restore token. Needs --restore-token. Default: none.",
            ),
            (
                "--restore-token <file>",
                "Portal session: The file a restore token is kept in. A token it holds is sent \
                 with the session, and a token the portal answers with is written to it, mode \
                 0600. A capture never holds a token's text, only its length and its SHA-256.",
            ),
            (
                "--read-markers",
                "Read each buffer's pixels and look for a screen marker in them. The counter \
                 decoded, where the marker was found and a confidence are stored, never a pixel. \
                 Of a buffer in which no marker was decoded, figures of what its rows held are \
                 stored, from which no image can be rebuilt: How many pixels were zero, the one \
                 value every pixel had where they all had one, how many distinct values there \
                 were up to 256, the smallest and largest byte in each place of a pixel, and how \
                 many rows were the first row again. Without the flag no buffer's contents are \
                 touched.",
            ),
            (
                "--memory-buffers",
                "Portal route: Ask the compositor for buffers in shared memory and no DMA-BUF, \
                 which are the buffers --read-markers can read. It is another path through \
                 the compositor than DMA-BUF.",
            ),
            (
                "--no-dmabuf-map",
                "With --read-markers: Map no DMA-BUF. On the portal route the instrument's \
                 helper maps none, and a DMA-BUF is then read only where the PipeWire client \
                 library mapped it, as every capture before the helper was; with --buffers \
                 dmabuf on ext-image-copy-capture, libgbm's mapping reads none.",
            ),
            (
                "--hold-buffers <N|all>",
                "Portal route: Keep the first N buffers the stream gives, or all of them, and give none back until --hold-for has gone by from the first. A consumer that holds every buffer of its sender's pool and then lets them go is what shows a sender that stops sending when none comes back. Each held buffer is recorded as any other, and the release as buffers_released, with how long nothing came meanwhile. THIS LEAKS ONE PIPEWIRE STREAM OBJECT PER RUN, in this mode only: The crate forbids unsafe code, and the library's buffer guard gives its buffer back when it is dropped, so a buffer can be kept past the event that dequeued it only by keeping the stream it borrows for good. The stream is disconnected when the read ends, and the process ends with the command. Not with --soak.",
            ),
            (
                "--hold-for <duration>",
                "With --hold-buffers: How long the held buffers are kept, counted from the first, as 500ms, 2s or 1m (default: 2s). The read lasts until they are given back, so give --duration room beyond it, and --frames more than --hold-buffers.",
            ),
            (
                "--pixel-formats <LIST>",
                "Portal route: The pixel formats the stream accepts, by SPA's names and the one preferred first, as RGBx,BGRx, from the eight 8-bit RGB formats RGBx, BGRx, xRGB, xBGR, RGBA, BGRA, ARGB and ABGR. Each is offered as a DMA-BUF format and again as a memory format, in this order, and a sender that gives a consumer its preferred format when both are on offer then gives the first of these. The default is BGRx,BGRA,RGBx,RGBA, the offer made before the option. Not on a Wayland capture protocol.",
            ),
            (
                "--modifiers <auto|linear|all|LIST>",
                "Portal route: The DRM format modifiers offered with the DMA-BUF formats. \
                 auto (default) offers the implicit modifier and the linear one, as every \
                 capture before the option did. linear offers the linear one alone. all reads \
                 the formats the stream's node lists before it connects and offers back every \
                 modifier the node lists, for each of the four pixel formats. A list offers \
                 exactly those: Numbers separated by commas, in hexadecimal with 0x or in \
                 decimal, or the words linear and invalid.",
            ),
            (
                "--window [<app-id|title|identifier>]",
                "ext-image-copy-capture only: Capture a window in the place of an output, the \
                 one whose app id, title or identifier this is. With no value, the window of \
                 `dsido screen animate`. Not with --output.",
            ),
            (
                "--cursor",
                "ext-image-copy-capture only: Also capture the cursor's own session over the \
                 source: Where the cursor is, its hotspot, when it enters and leaves, and the \
                 frames of its image.",
            ),
        ],
        examples: &[
            "dsisee capture probe --duration 5",
            "dsisee --json capture probe --duration 5 --output DP-1",
            "dsisee capture probe --route wlr-screencopy",
            "dsisee capture probe --read-markers --duration 10 --out capture.json",
            "dsisee capture probe --route portal --read-markers --memory-buffers --out capture.json",
            "dsisee capture probe --route portal --modifiers linear --read-markers --out linear.json",
            "dsisee capture probe --route portal --modifiers linear --read-markers --no-dmabuf-map --out unmapped.json",
            "dsisee capture probe --route portal --cursor-mode metadata --duration 15 --out cursor.json",
            "dsisee capture probe --route portal --source-types virtual --out virtual.json",
            "dsisee capture probe --route portal --persist permanent --restore-token cast.token --out restored.json",
            "dsisee capture probe --window --cursor --read-markers --out window.json",
            "dsisee capture probe --window org.example.Editor",
        ],
        needs: "A Wayland session whose compositor offers wl_shm and a capture protocol: \
                ext_image_copy_capture_manager_v1 with \
                ext_output_image_capture_source_manager_v1, or zwlr_screencopy_manager_v1. \
                wlroots compositors and Hyprland offer at least one; Sway 1.9 offers only the \
                second; GNOME and KDE offer neither, and their route, the ScreenCast portal, \
                is timed only by a build that also has the pipewire feature. Built with the \
                capture feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "On the portal route, a portal that is not running is started for this command: It looks first, records what it \
                found as frontend_before, asks D-Bus to start the portal as a step of its own \
                (activate_portal, apart from connect_portal), and says so in its output. Reads the registry, picks the capture route, and says which it picked and \
                why, in the text output and under summary.route in JSON: \
                ext-image-copy-capture-v1 when its two globals are advertised, wlr-screencopy \
                when only zwlr_screencopy_manager_v1 is. With neither it asks the portal \
                whether it exports ScreenCast, which creates no session. The portal route \
                shows a permission dialog, so auto takes it only with --allow-dialogs, and \
                without the flag the command exits 1 and names the flag; --route portal asks \
                for it by name. With no route at all it exits 1 and names all three. --route \
                takes a route by name; a protocol that is not advertised then fails as not \
                available. Through the portal route it opens a ScreenCast session as `capture \
                observe` does, reads the PipeWire stream for the duration, and summarizes its \
                buffers: The interval between them by the instrument's arrival time and by \
                the producer's pts, each on its own clock, gaps, damage, the share of DMA-BUF \
                and memory buffers, and the time from Start being answered to the first \
                buffer. That takes the PipeWire client, which a build has only with the \
                pipewire feature, because it links libpipewire. A build without it cannot \
                time a stream it cannot read: It says so and exits 1 before any dialog is \
                opened, and `capture observe --route portal` still opens the portal session \
                and records it. --session, --persist, --restore-token and a `virtual` source \
                type do here what they do for `capture observe`, whose help describes the \
                records each adds: The one RemoteDesktop session a remote desktop server \
                opens, a restore token sent and kept (a Start with one is timed as \
                start_with_token and judged in the health summary), and the watch of the \
                wl_output globals beside a session that asked for a virtual monitor. Through a Wayland protocol it runs that \
                protocol's dissector for the duration and \
                summarizes its records; `capture observe` prints the same records without the \
                timing. It connects as a Wayland client, binds every output to learn its name, \
                and requests frames of the chosen one into a shared-memory buffer one after \
                another. Through ext-image-copy-capture that is a capture session; through \
                wlr-screencopy each frame is its own request, the first copied at once and the \
                rest with copy_with_damage, which waits for the output to change, and the \
                presentation time comes with the ready event. Three series are computed, each on one clock. Request to ready: \
                from each capture request to its ready event, as count, minimum, median, 95th \
                and 99th percentile, maximum and jitter. Ready to ready: the interval between \
                successive ready events, as the same figures, with each interval longer than \
                three times the median listed as a gap; with fewer than two ready frames the \
                report says gaps were not looked for. Presentation to presentation: the \
                interval between successive presentation times, on the compositor's clock (JSON \
                only). On ext-image-copy, whose protocol names the monotonic clock, a time later \
                than the arrival of the record that carried it cannot be on that clock: It is \
                left out, no interval reaches across it, and how many were left out is \
                printed. estimated_capture_rate_hz is one second divided by the median ready \
                interval: an estimate, and the rate this probe's own request loop reached, not \
                the output's refresh rate. Damage is the mean number of rectangles and of \
                pixels per ready frame. An --output name that no output has exits 1 and lists \
                the names that exist; the first output is never used in its place. An output \
                advertised below wl_output version 4 sends no name and cannot be selected by \
                one. With no frame ready the command exits 1. The Wayland protocols involve no \
                permission dialog, because they have none. With --read-markers each buffer is searched for the screen marker a window \
                of `dsido screen animate` or `dsisee input witness --markers` draws, and a \
                marker_read record is written for it in the buffer's batch: The outcome \
                (decoded, not_decodable, not_found or not_read), the counter and the emitter \
                when decoded, where the block was found in buffer pixels, a confidence from 0 \
                to 1 (the smallest distance of any cell's luma from the middle of the range), \
                whether the rows were read from the bottom up, what memory the pixels were \
                read from, the bytes copied, and when the reading began and ended. No pixel \
                is stored, and this package maps nothing itself: A frame of the two \
                Wayland protocols is in a wl_shm pool the instrument made over a file of its \
                own and is read back through that file, the rows the last marker was in \
                first and the whole buffer only when it is not there; with --buffers dmabuf a frame of \
                ext-image-copy-capture is in a DMA-BUF the instrument allocated through \
                libgbm and is read through libgbm's own read-only mapping (gbm_bo_map), \
                which gives linear rows whatever the buffer's modifier, with read_path \
                \"libgbm map (gbm_bo_map), read-only\" and map_stride the stride the \
                mapping gave, and a mapping libgbm refused is recorded as not read with its \
                reason; a buffer of a screen \
                cast is read where the PipeWire client library mapped it, which the stream \
                is then connected asking for (MAP_BUFFERS): A memory buffer always, and a \
                DMA-BUF when its producer set MAPPABLE among its data flags. A DMA-BUF the \
                library did not map is read through the instrument's helper when the stream's \
                format is fixed on the linear modifier (0x0): The helper, which is the one \
                crate here with unsafe code and is in a build with the pipewire feature only, \
                maps the buffer read-only, copies the rows asked for between a \
                DMA_BUF_IOCTL_SYNC that starts a read and one that ends it, and unmaps. The \
                reading's read_path is then \"helper mmap, read-only, synced\", its \
                bytes_copied the rows copied, and a refusal of the helper (mmap refused, a \
                sync refused, a size that does not fit the buffer) is recorded as not read \
                with the helper's reason. --no-dmabuf-map turns the helper off, and such a \
                buffer is then recorded as not read with the reason \"DMA-BUF not mappable\", \
                which goes on to name the data flags the buffer came with. A DMA-BUF of a \
                format that names no modifier but the implicit one is recorded so with or \
                without the helper: Its layout is the driver's own. A DMA-BUF whose format is \
                fixed on a modifier other than the linear one is never read as pixels, mapped \
                or not, and is recorded as not read with the reason \"modifier <number> is not \
                linear\". Where the library mapped a DMA-BUF the instrument issues no \
                DMA_BUF_IOCTL_SYNC. A pixel format other than \
                the four-byte ones (Xrgb8888, Argb8888, Xbgr8888, Abgr8888; BGRx, BGRA, RGBx, \
                RGBA) is recorded as not read. A marker is found at a fifth of its drawn size \
                and up, upright or upside down, and not rotated. The reading happens after \
                the buffer's arrival is stamped, so it moves no arrival time; on the Wayland \
                routes the next frame is requested only after it, and on the portal route \
                the buffer goes back to the compositor only after it, which is the cost the \
                record's two stamps give. The capture header says whether pixel reading was \
                on and what it cost in all (instrument.pixel_reading), a pixel_reading record \
                says so before the first buffer, and the command prints how many buffers \
                were decoded and not. --memory-buffers, for the portal route, offers the \
                compositor the four pixel formats with no modifier and takes MemPtr and \
                MemFd buffers and no DMA-BUF, so that the stream's buffers are ones that can \
                be read; on another route it is refused. --modifiers, for the portal route, \
                says which DRM format modifiers go with the DMA-BUF formats the stream \
                offers; the default is the offer made before the option, so that earlier \
                captures stay comparable. With all, the stream is connected only after its \
                node has answered with the formats it lists, and each pixel format is \
                offered with exactly the modifiers the node lists for it; a node that lists \
                none is offered memory formats alone, and the record says so. The \
                stream_connect record holds what was asked and each modifier offered, a \
                node_param record the modifiers the node lists, and a param_changed record \
                of a Format whether its modifier is fixed on one value and which, so the \
                capture shows whether a second Format arrived when the producer fixed it. \
                A modifier is described by its number, its vendor byte with the vendor's \
                name where the kernel's header has one, and the vendor's value; only the \
                linear and the implicit modifier are named. A modifier this instrument \
                could not import is still a valid observation: No buffer is mapped unless \
                --read-markers asks for it. --modifiers on another route, or together with \
                --memory-buffers, is refused. --no-dmabuf-map on another route, without \
                --read-markers, or together with --memory-buffers, is refused too. `dsitell glass` pairs the capture \
                with the capture of the window that drew the markers. With --cursor-mode metadata the stream is asked for the cursor beside the frames, and what its buffers say of the cursor is measured: How many buffers carried a cursor metadata block and how many of those name a cursor (a block whose id is 0 is SPA's \"no cursor information here\"), in how many buffers the position differs from the buffer before, how many of those came with a frame and how many in a buffer whose first chunk holds no bytes, how many buffers carried a bitmap and how often the image changed. Of a cursor's image the capture holds its size, its hotspot, its length and its SHA-256, and never the image: The hash is made where the client library hands the image out, only in this mode, and only for an image the metadata places inside the bytes the instrument asked for, and how long it took is recorded beside it (image_hashed_in_ns). The summary's cursor member and the text output give the counts, the interval between position updates with its estimated rate, and how long a position that came alone waited for the next buffer with a frame, which is as long as the screen stays unchanged and no latency. `dsitell timing` lists them as portal_screencast.cursor.position_interval, .image_interval and .position_to_frame, and, given a `dsido` capture of a pointer motion taken meanwhile on the same machine and boot, portal_screencast.cursor.motion_to_position: From the motion being requested to the first buffer after it whose cursor position differs. Every time is the arrival of a buffer on the instrument's clock, which is when a consumer of the stream learned of the cursor and not when it moved. A stream asked for the cursor as metadata whose buffers carry no cursor block raises CAP-013. With --window the source is a window and no output. The toplevels the compositor lists through ext_foreign_toplevel_list_v1 are recorded, each with the title, app id and identifier its handle sent, and the one whose app id, title or identifier equals the value is made a source through ext_foreign_toplevel_image_capture_source_manager_v1. A name no window has ends the command as not available and a name several have as failed, each listing the windows there are; the identifier is a window's own. With no value the window is the one `dsido screen animate` opens (app id dsido-screen-animate), so that the marker in each of its frames is read back from a capture of the window alone. A window that is resized names new buffer constraints, and the buffer is made anew for them. The window titles of every listed window are in the capture as sent. `dsitell bundle` and `dsitell scrub` replace them with placeholders, and the application identifiers too with --redact-app-ids. With --cursor a second session is opened for the cursor's image over the same source (create_pointer_cursor_session, for the seat's pointer): Its enter, leave, position and hotspot events are recorded as cursor.enter, cursor.leave, cursor.position and cursor.hotspot, and its own stream of frames under the same members as the source's with cursor. in front, numbered on their own and never pooled with the source's. When a frame of the cursor becomes ready is the compositor's to decide, and the report asserts neither way: With --cursor each frame's bytes are read back from the instrument's own buffer and hashed (FNV-1a over 64 bits, recorded as cursor.image with the length, the hash and the two stamps of the reading; no pixel is kept, and a buffer over 1024 by 1024 pixels is not read), and the report says how many frames became ready a second, how many held the same bytes as the frame before and how many did not, and which behavior those counts fit: A compositor that makes a frame ready when the image changes, where no frame held the bytes of the one before and the time from a request is the time to the next change and no latency, or one that does not wait for a change, where frames did and the time is its time to answer and the rate that of the instrument's own request loop. With fewer than two hashed frames it says that the capture does not tell. The hashing is done after the ready event was stamped, and the next request of the cursor's session waits for it. A seat with no pointer has no cursor to capture, which is recorded as cursor_session_not_opened and ends nothing. Both flags are refused on wlr-screencopy, which captures outputs only, and on the portal route, where a window is asked for with --source-types window and the cursor with --cursor-mode metadata.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "capture")]
    CommandDoc {
        name: "capture observe",
        aliases: &[],
        category: Category::Capture,
        summary: "Record every capture session and frame event",
        syntax: "capture observe [--duration <seconds>] [--frames <count>] [--output <name>] [--route <route>] [--allow-dialogs] [--source-types <types>] [--session <kind>] [--persist <mode>] [--restore-token <file>] [--read-markers] [--memory-buffers] [--no-dmabuf-map] [--modifiers <auto|linear|all|LIST>] [--pixel-formats <LIST>] [--hold-buffers <N|all>] [--hold-for <duration>] [--soak <duration>] [--soak-cap <size>] [--soak-progress <duration>] [--window [<name>]] [--cursor] [--until-file <path>] [--quiet-reference <seconds>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "Longest time to record (default: 2).",
            ),
            (
                "-f, --frames <count>",
                "Stop after this many frames (default: 5).",
            ),
            (
                "-o, --output <name>",
                "The output to capture, by the name wl_output gives it. Default: the first \
                 output the compositor advertises. Not for the portal route.",
            ),
            (
                "--route <auto|ext-image-copy|wlr-screencopy|portal>",
                "The capture route to use. Default: auto, the Wayland capture protocol the \
                 compositor advertises, ext-image-copy-capture when it advertises both, and \
                 the ScreenCast portal when it advertises neither and --allow-dialogs is given.",
            ),
            (
                "--allow-dialogs",
                "Let --route auto take the portal route, which shows a permission dialog.",
            ),
            (
                "--dialog-timeout <seconds>",
                "Portal route: Longest wait for the dialog to be answered (default: 120; 0 for \
                 no limit).",
            ),
            (
                "--source-types <monitor|window|virtual>[,...]",
                "Portal route: The kinds of source the dialog may offer (default: monitor). \
                 `virtual` asks the desktop for a virtual monitor, and has the wl_output \
                 globals watched while the session lives.",
            ),
            (
                "--cursor-mode <hidden|embedded|metadata>",
                "Portal route: How the cursor appears in the stream (default: embedded). With \
                 metadata the cursor comes beside the frames, and its position updates and the \
                 changes of its image are counted and timed; of the image only its size, \
                 hotspot, length and SHA-256 are kept.",
            ),
            (
                "--session <screen-cast|remote-desktop>",
                "Portal route: The kind of session the streams are asked for on. screen-cast \
                 (default) is a ScreenCast session. remote-desktop is one RemoteDesktop session \
                 with the keyboard and the pointer selected and the sources selected on it, \
                 which is what a remote desktop server opens.",
            ),
            (
                "--persist <none|transient|permanent>",
                "Portal session: Ask the portal to keep the permission, for as long as this \
                 program runs (transient) or until it is revoked (permanent), which has it \
                 answer Start with a restore token. Needs --restore-token. Default: none.",
            ),
            (
                "--restore-token <file>",
                "Portal session: The file a restore token is kept in. A token it holds is sent \
                 with the session, and a token the portal answers with is written to it, mode \
                 0600. A capture never holds a token's text, only its length and its SHA-256.",
            ),
            (
                "--read-markers",
                "Read each buffer's pixels and look for a screen marker in them. The counter \
                 decoded, where the marker was found and a confidence are stored, never a pixel. \
                 Of a buffer in which no marker was decoded, figures of what its rows held are \
                 stored, from which no image can be rebuilt: How many pixels were zero, the one \
                 value every pixel had where they all had one, how many distinct values there \
                 were up to 256, the smallest and largest byte in each place of a pixel, and how \
                 many rows were the first row again. Without the flag no buffer's contents are \
                 touched.",
            ),
            (
                "--memory-buffers",
                "Portal route: Ask the compositor for buffers in shared memory and no DMA-BUF, \
                 which are the buffers --read-markers can read. It is another path through \
                 the compositor than DMA-BUF.",
            ),
            (
                "--no-dmabuf-map",
                "With --read-markers: Map no DMA-BUF. On the portal route the instrument's \
                 helper maps none, and a DMA-BUF is then read only where the PipeWire client \
                 library mapped it, as every capture before the helper was; with --buffers \
                 dmabuf on ext-image-copy-capture, libgbm's mapping reads none.",
            ),
            (
                "--hold-buffers <N|all>",
                "Portal route: Keep the first N buffers the stream gives, or all of them, and give none back until --hold-for has gone by from the first. A consumer that holds every buffer of its sender's pool and then lets them go is what shows a sender that stops sending when none comes back. Each held buffer is recorded as any other, and the release as buffers_released, with how long nothing came meanwhile. THIS LEAKS ONE PIPEWIRE STREAM OBJECT PER RUN, in this mode only: The crate forbids unsafe code, and the library's buffer guard gives its buffer back when it is dropped, so a buffer can be kept past the event that dequeued it only by keeping the stream it borrows for good. The stream is disconnected when the read ends, and the process ends with the command. Not with --soak.",
            ),
            (
                "--hold-for <duration>",
                "With --hold-buffers: How long the held buffers are kept, counted from the first, as 500ms, 2s or 1m (default: 2s). The read lasts until they are given back, so give --duration room beyond it, and --frames more than --hold-buffers.",
            ),
            (
                "--pixel-formats <LIST>",
                "Portal route: The pixel formats the stream accepts, by SPA's names and the one preferred first, as RGBx,BGRx, from the eight 8-bit RGB formats RGBx, BGRx, xRGB, xBGR, RGBA, BGRA, ARGB and ABGR. Each is offered as a DMA-BUF format and again as a memory format, in this order, and a sender that gives a consumer its preferred format when both are on offer then gives the first of these. The default is BGRx,BGRA,RGBx,RGBA, the offer made before the option. Not on a Wayland capture protocol.",
            ),
            (
                "--modifiers <auto|linear|all|LIST>",
                "Portal route: The DRM format modifiers offered with the DMA-BUF formats. \
                 auto (default) offers the implicit modifier and the linear one, as every \
                 capture before the option did. linear offers the linear one alone. all reads \
                 the formats the stream's node lists before it connects and offers back every \
                 modifier the node lists, for each of the four pixel formats. A list offers \
                 exactly those: Numbers separated by commas, in hexadecimal with 0x or in \
                 decimal, or the words linear and invalid.",
            ),
            (
                "--soak <duration>",
                "A long run: Record for this long (as 90s, 30m or 2h) in the place of \
                 --duration, and write the capture to --out as a stream while the run goes. \
                 Needs --out.",
            ),
            (
                "--soak-cap <size>",
                "With --soak: End the run when its file reaches this size, as 500M or 4G in \
                 powers of 1024 (default: 4G; 0 for no cap).",
            ),
            (
                "--soak-progress <duration>",
                "With --soak: Say on standard error how far the run is, this often (default: \
                 60s; 0 for never). Nothing is said with --json.",
            ),
            (
                "--window [<app-id|title|identifier>]",
                "ext-image-copy-capture only: Capture a window in the place of an output, the \
                 one whose app id, title or identifier this is. With no value, the window of \
                 `dsido screen animate`. Not with --output.",
            ),
            (
                "--cursor",
                "ext-image-copy-capture only: Also capture the cursor's own session over the \
                 source: Where the cursor is, its hotspot, when it enters and leaves, and the \
                 frames of its image.",
            ),
            (
                "--until-file <path>",
                "End the capture when something appears at this path. It is how a capture is ended together with what it runs beside: `dsido screen animate --soak 10m --out a.jsonl; touch <path>` in one shell, and this flag in the other. A path that is there already is refused.",
            ),
            (
                "--quiet-reference <seconds>",
                "Before the capture, hold still for this many seconds with nothing capturing, and read the compositor's processor time at both ends of the wait (machine_state with `when` reference_start and reference_end). The report then gives the compositor's milliseconds for each captured frame: The run's ticks less the quiet window's rate over the run's time, over the frames delivered, and the run's ticks alone beside it. A tick is a whole count, so a short run or window is coarse. Not with --soak.",
            ),
        ],
        examples: &[
            "dsisee capture observe",
            "dsisee capture observe --frames 300 --duration 10 --quiet-reference 10",
            "dsisee --json capture observe --frames 20 --duration 5",
            "dsisee capture observe --route portal --cursor-mode metadata",
            "dsisee capture observe --allow-dialogs --out cast.json",
            "dsisee capture observe --read-markers --frames 60 --duration 5 --out capture.json",
            "dsisee capture observe --route portal --source-types virtual --duration 10 --out virtual.json",
            "dsisee capture observe --route portal --session remote-desktop --source-types virtual --out host.json",
            "dsisee capture observe --route portal --persist permanent --restore-token cast.token --out first.json",
            "dsisee capture observe --read-markers --soak 30m --out capture.jsonl",
            "dsisee capture observe --route portal --soak 30m --read-markers --out cast.jsonl",
            "dsisee capture observe --window --cursor --read-markers --out window.json",
            "dsisee capture observe --window org.example.Editor",
            "dsisee capture observe --soak 11m --until-file animate.done --read-markers --out capture.jsonl",
        ],
        needs: "A Wayland session whose compositor offers wl_shm and a capture protocol: \
                ext_image_copy_capture_manager_v1 with \
                ext_output_image_capture_source_manager_v1, or zwlr_screencopy_manager_v1. Or, \
                for the portal route, the session bus, a portal that exports ScreenCast, and a \
                person at the desktop to answer the dialog. Built with the capture feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "On the portal route, a portal that is not running is started for this command: It looks first, records what it \
                found as frontend_before, asks D-Bus to start the portal as a step of its own \
                (activate_portal, apart from connect_portal), and says so in its output. Picks the capture route as `capture probe` does, says which and why, runs the \
                same capture and records each event as it \
                arrives. No dialog appears unless the portal route is taken, which needs \
                --allow-dialogs or --route portal. Through wlr-screencopy that is, for each frame, the buffer the \
                compositor asks for (buffer, linux_dmabuf, buffer_done), flags, damage, and \
                ready with its presentation time, or failed, with the instrument's \
                capture_output and copy requests as operations. Through ext-image-copy-capture: each output's name and description, buffer size, shared-memory format, \
                DMA-BUF device and formats with their modifiers, and for each frame its \
                transform, damage, presentation time, and ready or failed. What the instrument \
                asks for is recorded too, as operations: the source it created and from which \
                output, the buffer, and each frame's capture request. A presentation_time \
                record carries the compositor's clock; every record carries the instrument's \
                arrival time; the two are never combined into one figure. Stops at the frame \
                limit or the duration, whichever comes first. Through the portal route it \
                opens a ScreenCast session the way a first-time caller does: CreateSession, \
                SelectSources with the source types and cursor mode asked for, Start, which \
                shows the dialog in which a person chooses what is shared, and \
                OpenPipeWireRemote. Unless --persist or --restore-token is given, no restore \
                token is sent and none is asked for, so the dialog is shown and nothing stays \
                in the portal's permission store. With --persist the session asks the portal to keep the permission (persist_mode 1 \
                for transient, 2 for permanent), and the restore token Start then answers with is \
                written to the --restore-token file, mode 0600; without a file --persist is a \
                usage error, since a capture never holds a token's text. With a file that holds \
                a token, the token is sent, and is used up by being sent whether or not the \
                portal takes it. The request's record (sources_requested, or devices_requested on a RemoteDesktop \
                session) holds persist_mode, \
                restore_token_sent, and the token's length and SHA-256; restore_token_issued \
                holds whether Start answered with a new one, its length and hash, whether it is \
                the one that was sent, and whether it was stored. The instrument cannot see a \
                dialog, so whether one was skipped is judged from how long Start took: Under \
                one second is read as no dialog. That threshold is an assumption of this tool \
                and is said to be one wherever the judgment is printed; a Start that was not \
                answered before --dialog-timeout, or was cancelled, is read as a dialog without \
                it (findings PORTAL-009 and PORTAL-010). `dsitell timing` lists such a Start as \
                start_with_token, apart from a start that went through the dialog. With --session remote-desktop the session is created and started through the \
                RemoteDesktop interface: SelectDevices names the keyboard and the pointer and \
                carries the persistence, since the portal takes it nowhere else for such a \
                session, ScreenCast.SelectSources is called on the same session, and Start \
                answers with the devices (devices_selected) and the streams. ConnectToEIS is \
                not called, and no input is sent. With `virtual` among --source-types the \
                portal's AvailableSourceTypes is read and recorded (source_types_available), \
                and a second Wayland client watches the wl_output globals from before the \
                session is created until after it is closed: output_watch lists the outputs \
                that were there, output_appeared, output_described and output_removed record \
                each that came or went with the time it arrived, and output_watch_end says \
                which were still there up to 3 seconds after the session's Close was answered. \
                From these come the time from Start being answered to the output appearing \
                (or the other way round where the output was there first), to the first \
                buffer, and from Close to the output's removal, and the findings CAP-010, a \
                virtual monitor asked for and none given, and CAP-011, a virtual output left \
                behind. Only wl_output is watched by this command: Run `dsisee output observe \
                --duration` beside it for what xdg-output, KWin's devices or Mutter's \
                DisplayConfig say of the same output, and give `dsitell timing` both captures. \
                In a build without the pipewire feature a session that asked for a virtual \
                monitor is held open for --duration, so that the watch has a session to see. \
                --persist, --restore-token and --session are refused on a route that is not \
                the portal's. Recorded: Each step as an operation with its start and end, the step named \
                portal_start being the wait for the dialog and marked awaits_person; the \
                interface version; what was asked for, as the portal's bits with their names; \
                each stream the portal answered with, its node id and every property the \
                portal sent (id, position, size, source_type, mapping_id, pipewire_serial), a \
                property it left out being left out; and that the PipeWire remote was \
                received. A build with the pipewire feature then reads each stream with a \
                PipeWire client, mapping no buffer and reading no pixel. Recorded: The \
                formats the instrument said it accepts (BGRx, BGRA, RGBx and RGBA, each first \
                as DMA-BUF with the implicit and the linear modifier and then as memory); \
                the formats the node enumerates; each change of the stream's state; the \
                format chosen; the buffer and metadata parameters the instrument answered \
                with; and each buffer up to --frames or --duration, with both of its times, \
                the instrument's arrival and the producer's pts, each data block's type, \
                sizes, stride and offset, and each metadata block it carries (header, crop, \
                damage, cursor, transform). A stream that ends early is recorded as \
                stream_closed with how, the portal session's Closed signal among the ways. \
                A build without the feature has no PipeWire client: Each stream is recorded \
                as pipewire_stream with its buffers not read and that reason, and --duration \
                and --frames have nothing to apply to. Either way the session is then ended \
                by calling its Close. --output is refused with the portal \
                route, since the person answering the dialog chooses the source. The wait \
                for the dialog is bounded by --dialog-timeout and does not count against the \
                global --timeout; a declined dialog is reported as refused and an unanswered \
                one as timed out, with exit code 2. When the wait begins, a line on standard \
                error says so and that the dialog may have opened behind other windows; it is \
                left out with --json. The text output counts records by \
                kind, or for the portal route lists the steps with their lengths and the \
                streams; the JSON output is the capture. With --read-markers each buffer is searched for the screen marker a window \
                of `dsido screen animate` or `dsisee input witness --markers` draws, and a \
                marker_read record is written for it in the buffer's batch: The outcome \
                (decoded, not_decodable, not_found or not_read), the counter and the emitter \
                when decoded, where the block was found in buffer pixels, a confidence from 0 \
                to 1 (the smallest distance of any cell's luma from the middle of the range), \
                whether the rows were read from the bottom up, what memory the pixels were \
                read from, the bytes copied, and when the reading began and ended. No pixel \
                is stored, and this package maps nothing itself: A frame of the two \
                Wayland protocols is in a wl_shm pool the instrument made over a file of its \
                own and is read back through that file, the rows the last marker was in \
                first and the whole buffer only when it is not there; with --buffers dmabuf a frame of \
                ext-image-copy-capture is in a DMA-BUF the instrument allocated through \
                libgbm and is read through libgbm's own read-only mapping (gbm_bo_map), \
                which gives linear rows whatever the buffer's modifier, with read_path \
                \"libgbm map (gbm_bo_map), read-only\" and map_stride the stride the \
                mapping gave, and a mapping libgbm refused is recorded as not read with its \
                reason; a buffer of a screen \
                cast is read where the PipeWire client library mapped it, which the stream \
                is then connected asking for (MAP_BUFFERS): A memory buffer always, and a \
                DMA-BUF when its producer set MAPPABLE among its data flags. A DMA-BUF the \
                library did not map is read through the instrument's helper when the stream's \
                format is fixed on the linear modifier (0x0): The helper, which is the one \
                crate here with unsafe code and is in a build with the pipewire feature only, \
                maps the buffer read-only, copies the rows asked for between a \
                DMA_BUF_IOCTL_SYNC that starts a read and one that ends it, and unmaps. The \
                reading's read_path is then \"helper mmap, read-only, synced\", its \
                bytes_copied the rows copied, and a refusal of the helper (mmap refused, a \
                sync refused, a size that does not fit the buffer) is recorded as not read \
                with the helper's reason. --no-dmabuf-map turns the helper off, and such a \
                buffer is then recorded as not read with the reason \"DMA-BUF not mappable\", \
                which goes on to name the data flags the buffer came with. A DMA-BUF of a \
                format that names no modifier but the implicit one is recorded so with or \
                without the helper: Its layout is the driver's own. A DMA-BUF whose format is \
                fixed on a modifier other than the linear one is never read as pixels, mapped \
                or not, and is recorded as not read with the reason \"modifier <number> is not \
                linear\". Where the library mapped a DMA-BUF the instrument issues no \
                DMA_BUF_IOCTL_SYNC. A pixel format other than \
                the four-byte ones (Xrgb8888, Argb8888, Xbgr8888, Abgr8888; BGRx, BGRA, RGBx, \
                RGBA) is recorded as not read. A marker is found at a fifth of its drawn size \
                and up, upright or upside down, and not rotated. The reading happens after \
                the buffer's arrival is stamped, so it moves no arrival time; on the Wayland \
                routes the next frame is requested only after it, and on the portal route \
                the buffer goes back to the compositor only after it, which is the cost the \
                record's two stamps give. The capture header says whether pixel reading was \
                on and what it cost in all (instrument.pixel_reading), a pixel_reading record \
                says so before the first buffer, and the command prints how many buffers \
                were decoded and not. --memory-buffers, for the portal route, offers the \
                compositor the four pixel formats with no modifier and takes MemPtr and \
                MemFd buffers and no DMA-BUF, so that the stream's buffers are ones that can \
                be read; on another route it is refused. --modifiers, for the portal route, \
                says which DRM format modifiers go with the DMA-BUF formats the stream \
                offers; the default is the offer made before the option, so that earlier \
                captures stay comparable. With all, the stream is connected only after its \
                node has answered with the formats it lists, and each pixel format is \
                offered with exactly the modifiers the node lists for it; a node that lists \
                none is offered memory formats alone, and the record says so. The \
                stream_connect record holds what was asked and each modifier offered, a \
                node_param record the modifiers the node lists, and a param_changed record \
                of a Format whether its modifier is fixed on one value and which, so the \
                capture shows whether a second Format arrived when the producer fixed it. \
                A modifier is described by its number, its vendor byte with the vendor's \
                name where the kernel's header has one, and the vendor's value; only the \
                linear and the implicit modifier are named. A modifier this instrument \
                could not import is still a valid observation: No buffer is mapped unless \
                --read-markers asks for it. --modifiers on another route, or together with \
                --memory-buffers, is refused. --no-dmabuf-map on another route, without \
                --read-markers, or together with --memory-buffers, is refused too. `dsitell glass` pairs the capture \
                with the capture of the window that drew the markers. With --cursor-mode metadata the stream is asked for the cursor beside the frames, and what its buffers say of the cursor is measured: How many buffers carried a cursor metadata block and how many of those name a cursor (a block whose id is 0 is SPA's \"no cursor information here\"), in how many buffers the position differs from the buffer before, how many of those came with a frame and how many in a buffer whose first chunk holds no bytes, how many buffers carried a bitmap and how often the image changed. Of a cursor's image the capture holds its size, its hotspot, its length and its SHA-256, and never the image: The hash is made where the client library hands the image out, only in this mode, and only for an image the metadata places inside the bytes the instrument asked for, and how long it took is recorded beside it (image_hashed_in_ns). The summary's cursor member and the text output give the counts, the interval between position updates with its estimated rate, and how long a position that came alone waited for the next buffer with a frame, which is as long as the screen stays unchanged and no latency. `dsitell timing` lists them as portal_screencast.cursor.position_interval, .image_interval and .position_to_frame, and, given a `dsido` capture of a pointer motion taken meanwhile on the same machine and boot, portal_screencast.cursor.motion_to_position: From the motion being requested to the first buffer after it whose cursor position differs. Every time is the arrival of a buffer on the instrument's clock, which is when a consumer of the stream learned of the cursor and not when it moved. A stream asked for the cursor as metadata whose buffers carry no cursor block raises CAP-013. With --soak the run lasts as long as --soak says and its capture is written to --out as a stream (one line of JSON for the header, one for each record as it is handed over, and one that closes it; docs/reference/capture-format.md), so that the command holds the records of one frame and a 64 KiB buffer in front of the file that is flushed after every hand-over. A run that is killed leaves the file without its closing line, which every reader accepts and says. The machine's state is recorded at the start and at the end as machine_state, as it is by every command that records for a window (`dsisee --help` says what it holds). The run ends itself when the file reaches --soak-cap, with the closing line written, cut_short_by size_cap and exit code 1. In place of the command's summary it prints how the run ended and how many records of each member were written, since the records are in the file and not in memory; `dsitell timing <file> --series <figure>` and `dsitell health <file>` read it. A long run has no limit on frames unless --frames names one. --soak goes through every capture route. On the portal route the session's records are written before the stream is read, and then the records of each event of the PipeWire stream as the event ends (a buffer and, with --read-markers, what was read of it), so the command holds one event's records; `dsitell timing <file> --series portal_screencast.buffer_interval` follows its buffers. The records of the output watch of a session that asked for a virtual monitor are written when the session has ended, after the stream's, each with the time it arrived. With --window the source is a window and no output. The toplevels the compositor lists through ext_foreign_toplevel_list_v1 are recorded, each with the title, app id and identifier its handle sent, and the one whose app id, title or identifier equals the value is made a source through ext_foreign_toplevel_image_capture_source_manager_v1. A name no window has ends the command as not available and a name several have as failed, each listing the windows there are; the identifier is a window's own. With no value the window is the one `dsido screen animate` opens (app id dsido-screen-animate), so that the marker in each of its frames is read back from a capture of the window alone. A window that is resized names new buffer constraints, and the buffer is made anew for them. The window titles of every listed window are in the capture as sent. `dsitell bundle` and `dsitell scrub` replace them with placeholders, and the application identifiers too with --redact-app-ids. With --cursor a second session is opened for the cursor's image over the same source (create_pointer_cursor_session, for the seat's pointer): Its enter, leave, position and hotspot events are recorded as cursor.enter, cursor.leave, cursor.position and cursor.hotspot, and its own stream of frames under the same members as the source's with cursor. in front, numbered on their own and never pooled with the source's. When a frame of the cursor becomes ready is the compositor's to decide, and the report asserts neither way: With --cursor each frame's bytes are read back from the instrument's own buffer and hashed (FNV-1a over 64 bits, recorded as cursor.image with the length, the hash and the two stamps of the reading; no pixel is kept, and a buffer over 1024 by 1024 pixels is not read), and the report says how many frames became ready a second, how many held the same bytes as the frame before and how many did not, and which behavior those counts fit: A compositor that makes a frame ready when the image changes, where no frame held the bytes of the one before and the time from a request is the time to the next change and no latency, or one that does not wait for a change, where frames did and the time is its time to answer and the rate that of the instrument's own request loop. With fewer than two hashed frames it says that the capture does not tell. The hashing is done after the ready event was stamped, and the next request of the cursor's session waits for it. A seat with no pointer has no cursor to capture, which is recorded as cursor_session_not_opened and ends nothing. Both flags are refused on wlr-screencopy, which captures outputs only, and on the portal route, where a window is asked for with --source-types window and the cursor with --cursor-mode metadata. With --until-file the capture ends when something appears at the path named, which is looked at every 50 ms with a stat and never opened. It is how a capture is ended with what it runs beside: A capture that outlasts an animation records a still screen at its end. The run then ended as it was asked to: Its dissector is marked cut_short_by until_file, a stream's closing line says ended until_file, and the exit code is 0. The path was chosen over a marker frame that would mean the end, because it needs no pixel to be read and so works on every route and for a DMA-BUF that cannot be mapped, because a marker would then mean two things, and because it ends a capture beside anything, a load or a witness too. What it leaves is the time between the animation's last commit and its shell reaching `touch`, in which a few buffers of the still screen may arrive; `dsitell timing --series` and `dsitell health` leave those out when given the animation's capture with --animation. Something that is at the path when the command starts is refused, since the run would end at once.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "clipboard routes",
        aliases: &[],
        category: Category::Clipboard,
        summary: "Say which routes to the clipboard this desktop offers",
        syntax: "clipboard routes [--out <file>]",
        args: &[("--out <file>", "Also write the capture to this file.")],
        examples: &["dsisee clipboard routes", "dsisee --json clipboard routes"],
        needs: "Nothing in particular. A Wayland display for the two data-control protocols and \
                the session bus for the portal route; a route whose source is not there is \
                reported as not examined.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Runs the dissectors a route's presence is read from and prints the clipboard \
                part of the health summary of their capture, which is what `dsitell health` \
                says of the same records. The registry dissector gives the globals, among them \
                ext_data_control_manager_v1 and zwlr_data_control_manager_v1 with their \
                versions, and wl_data_device_manager and the primary selection manager. The \
                portal dissector gives the interfaces, among them Clipboard and RemoteDesktop \
                with their versions; it starts no portal, so a portal that is not running is \
                reported as that. In a build with the clipboard feature the two data-control \
                dissectors run as well: Each binds its manager, asks for every seat's device \
                and records the offers and mime types of the selection and the primary \
                selection as they are, and reads no content. Three routes are reported, each \
                present, absent or not examined here, with the records it rests on: \
                ext-data-control-v1, wlr-data-control, and the portal's Clipboard interface, \
                which belongs to a RemoteDesktop session and so shows a permission dialog when \
                it is used. A data-control route is working when its dissector read the \
                selections. No dialog is opened here, so the portal route can only be present. \
                A desktop that offers neither data-control protocol, as GNOME does, is reported \
                as that: It is an observation and the finding CLIP-002, not a fault, and the \
                portal is then the one route.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "clipboard")]
    CommandDoc {
        name: "clipboard observe",
        aliases: &[],
        category: Category::Clipboard,
        summary: "Record the selections through one route, and read content on request",
        syntax: "clipboard observe [--duration <seconds>] [--read] [--mime <type>]... \
                 [--keep-content <bytes>] [--route <route>] [--allow-dialogs]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to go on recording changes of the selections (default: 0, which \
                 records the present state and returns).",
            ),
            (
                "--read",
                "Read the content of each selection that is seen. Recorded of it: Its length, \
                 its SHA-256 and when it arrived. Without the flag no content is read.",
            ),
            (
                "--mime <type>",
                "A mime type to read a selection as. May be given more than once, in order of \
                 preference; the first one the selection offers is read. Default: The first \
                 offered of text/plain;charset=utf-8, text/plain, UTF8_STRING, STRING, TEXT.",
            ),
            (
                "--max-bytes <bytes>",
                "Stop a read at this many bytes (default: 67108864).",
            ),
            (
                "--read-timeout <seconds>",
                "Longest a source may take to deliver a selection's content (default: 5).",
            ),
            (
                "--keep-content <bytes>",
                "Also store the first bytes of each content read in the capture (default: 0, \
                 which stores none). A clipboard can hold a password.",
            ),
            (
                "--route <auto|ext-data-control|wlr-data-control|portal>",
                "The route to use. Default: auto, the data-control protocol the compositor \
                 advertises, ext-data-control when it advertises both, and the portal when it \
                 advertises neither and --allow-dialogs is given.",
            ),
            (
                "--allow-dialogs",
                "Let --route auto take the portal route, which shows a permission dialog.",
            ),
            (
                "--dialog-timeout <seconds>",
                "Portal route: Longest wait for the dialog to be answered (default: 120; 0 for \
                 no limit). In a build with the eis feature.",
            ),
        ],
        examples: &[
            "dsisee clipboard observe",
            "dsisee clipboard observe --read --duration 30 --out watch.json",
            "dsisee clipboard observe --route portal --read --duration 30",
            "dsitell clipboard set.json watch.json",
        ],
        needs: "A Wayland session whose compositor offers ext_data_control_manager_v1 or \
                zwlr_data_control_manager_v1 (wlroots compositors, KDE and others do; GNOME \
                offers neither). Or, for the portal route, the session bus, a portal that \
                exports Clipboard and RemoteDesktop, a person at the desktop to answer the \
                dialog, and a build that also has the eis feature. Built with the clipboard \
                feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Reads the registry, picks the route, and says which it picked and why, in the \
                text output and under summary.route in JSON. Through a data-control protocol it \
                connects as a Wayland client, binds the manager, asks for every seat's device, \
                and records what the compositor sends, in the protocol's own events: Each offer \
                (data_offer), each mime type the offer names (offer), which offer is the seat's \
                selection and which its primary selection, or that one is empty, and each of \
                those changing for the duration. An offer a newer selection replaced is \
                destroyed, as the protocol requires. Both protocols record under the same \
                member names, since their events are the same, and each record carries the \
                mechanism of the protocol it came through. With --read each selection that is \
                seen is read as one mime type: The instrument's receive request is an operation \
                with the time it was sent, the content comes through a pipe, and the received \
                record gives its length, its SHA-256, whether the read ended with the end of \
                the data, and three times on the instrument's clock, when it was asked for, \
                when the first byte came and when it ended. The content itself is fed into the \
                digest and let go: Nothing of it is in the capture unless --keep-content says \
                how many bytes to keep. A selection that offers none of the wanted types is \
                recorded as content_not_read with what it offers. A read stops at --max-bytes \
                or after --read-timeout, and says which. On the portal route the pipe \
                SelectionRead hands out is waited on until it can be read, whether or not \
                the portal made it non-blocking, and one that never becomes readable within \
                --read-timeout ends as timed_out, with no byte, and not as failed. Through \
                the portal route, a portal \
                that is not running is started for this command, as a step of its own that is \
                recorded. It opens a RemoteDesktop session with the clipboard asked for \
                (RequestClipboard before Start), which shows a permission dialog, records each \
                step as an operation, the interface versions and whether the portal's answer \
                says the clipboard is enabled, and then records each SelectionOwnerChanged \
                signal as it was sent, every entry of its options with the entry's D-Bus \
                signature, and beside them the mime types read from it and whether the \
                session owns the selection. The mime types are read from an array of \
                strings and from a structure that holds one, which is how GNOME Shell 48.7 \
                sends them, and a selection is called cleared only when the signal as sent \
                names no mime type; with \
                --read it calls SelectionRead and records the content the same way. The \
                portal has no signal for the selection as it is when the session starts, so \
                only changes are seen. The session is closed before the command returns. \
                Nothing is set and nothing is changed. The duration is the window asked for \
                and does not count against the global --timeout; a run that the limit or a \
                signal ends writes what it recorded. Pair the capture with one `dsido \
                clipboard set --out` wrote, with `dsitell clipboard`.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "output observe",
        aliases: &[],
        category: Category::Outputs,
        summary: "Record every output through each interface that describes it",
        syntax: "output observe [--duration <seconds>] [--wake-services] [--out <file>] [--output <name>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to go on recording wl_output and xdg_output events (default: 0, \
                 which records the present state and returns).",
            ),
            (
                "--wake-services",
                "If a desktop's display configuration service is started on demand and is not \
                 running, ask D-Bus to start it, and record that the instrument did and how \
                 long it took.",
            ),
            ("--out <file>", "Also write the capture to this file."),
            (
                "-o, --output <name>",
                "Describe only the output of this name, through every interface that names it. \
                 Every output is still recorded. A name no interface gave ends the command as \
                 not available, with the names that were given.",
            ),
        ],
        examples: &[
            "dsisee output observe",
            "dsisee --json output observe",
            "dsisee output observe --duration 30 --out outputs.json",
            "dsisee output observe --wake-services",
            "dsisee output observe --output HDMI-A-1",
        ],
        needs: "Nothing in particular. A Wayland display for wl_output, xdg-output, \
                wlr-output-management and kde_output_device_v2, in a build with the outputs \
                feature; the session bus \
                for the display configuration interface of GNOME or KDE, in any build. An \
                interface that is not there is reported as not available.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Runs up to six dissectors and prints each output as each interface describes \
                it, then the outputs part of the health summary of that capture, which is what \
                `dsitell health` says of the same records. The registry dissector gives the \
                globals. The Mutter dissector calls GetCurrentState on \
                org.gnome.Mutter.DisplayConfig and the KScreen dissector getConfig on \
                org.kde.kscreen.Backend, each only when its bus name has an owner, since a \
                call to a name that has none would have the bus start a service and this \
                command starts nothing unseen. Such a service is normally started on demand, \
                by its first caller. So a name with no owner is recorded with \
                whether D-Bus lists it as activatable, the dissector is listed as not \
                available, and nothing is concluded about which desktop this is. On a KWin \
                session org.kde.KScreen is not what describes the outputs: Where it has no \
                owner and D-Bus cannot start it, the summary says that KWin describes outputs \
                through kde_output_device_v2 and that the D-Bus service is not present, and \
                raises nothing on it. With \
                --wake-services a service that is not running is started through \
                org.freedesktop.DBus.StartServiceByName: The state as found is recorded \
                first, then the request as an operation of the instrument with the time it \
                was sent and the time D-Bus answered, then the state afterwards. A name D-Bus \
                does not list is not asked for. Each answer is recorded raw, with the \
                signature its reply carried in a record of its own: The values as sent, under \
                the argument names the interface's own description gives them (serial, \
                monitors, logical_monitors and properties for Mutter; KScreen's answer is one \
                map and is recorded as that map), with the time the call was made and the time \
                it was answered. Nothing is written to either interface. In a build with the \
                outputs feature three more read the Wayland side. The kde-output-device \
                dissector reads KWin's kde_output_device_v2 objects, which is how KWin \
                describes each output, whichever way the compositor hands them out: It binds \
                every kde_output_device_v2 global (KWin on Plasma 6.5.6 advertises one for each \
                output), and it binds kde_output_device_registry_v2 (which KWin 6.8.2 \
                advertises in the place of those globals) and listens to the device the \
                registry announces for each output. Each bind is a record that names the \
                interface. It records each event: Position, physical size, make and model, \
                each mode with its size and rate, the current mode, scale, transform, whether \
                it is enabled, name, serial number, EDID, capabilities and the settings beside \
                them. Where kde_output_order_v1 is advertised it records the order of the \
                outputs too. It binds and listens and sends no request, and \
                kde_output_management_v2, which changes outputs, is never bound by this \
                command: `dsido output set` is what binds it. The device \
                protocol is bound at up to version 26, the newest this build has a \
                description of (protocols/kde-output-device-v2.xml), and its record says so \
                where the compositor advertises a later one. The wlr-output-management \
                dissector binds zwlr_output_manager_v1 and records every head and mode event \
                up to the manager's done, with its serial: Each head's name, description, \
                physical size, modes, whether it is enabled, its current mode, position, \
                transform and scale. It creates no configuration. The wayland-outputs \
                dissector binds every wl_output, asks zxdg_output_manager_v1 for the \
                xdg_output of each where the compositor offers it, and records each event \
                against the registry's name for the output's global: geometry, each mode with \
                its flags, the integer scale, the name and description, and the logical \
                position and size. A number the protocol defines as an enumeration is recorded \
                as sent with the protocol's name beside it, and a refresh rate in millihertz, \
                as the protocols send it. With --duration the wayland-outputs dissector goes \
                on recording, so that what an independent client is told while `dsido output \
                set` changes an output is in the capture with the time each event arrived; \
                `dsitell timing` given both captures then lists \
                output.apply_to_wl_output_event. An output two interfaces describe is listed \
                under each, and nothing merges the two: wl_output gives an integer scale where \
                the output management protocol gives the fractional one, and the difference \
                is what the capture is for. The duration is the window asked for and does not \
                count against the global --timeout. With --output the description that is printed, and outputs_described in the summary, hold only the output of that name; the capture holds every output either way, since a dissector records what the desktop says and not what was asked about.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "audio observe",
        aliases: &[],
        category: Category::Audio,
        summary: "Record the PipeWire graph and say what of it is audio",
        syntax: "audio observe [--out <file>]",
        args: &[("--out <file>", "Also write the capture to this file.")],
        examples: &[
            "dsisee audio observe",
            "dsisee --json audio observe",
            "dsisee audio observe --out audio.json",
        ],
        needs: "The pw-dump program (PipeWire's tools) and a running PipeWire daemon. The \
                pw-profiler program for the xrun count, which it gives only while a graph is \
                running.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Audio has no Wayland protocol and no portal: It is a part of the PipeWire \
                graph. The command runs the graph dissector, which records every object pw-dump \
                prints, verbatim, as `pipewire diagnose` does, and the profiler dissector for \
                two seconds, and then reads the audio part out of those records. A node whose \
                media.class is Audio/Sink is a playback device, Audio/Source a recording \
                device, Audio/Duplex both, Stream/Output/Audio a program that plays and \
                Stream/Input/Audio one that records. For each it prints the node's id, its \
                node.name, the state the daemon gives it (running, idle, suspended or error) \
                and, where the node has a Format parameter, the sample format, rate and \
                channels it was negotiated to; an idle node has none, and none is shown for \
                it. Links are counted when both of their ends are audio nodes. The default \
                sink and source are the default.audio.sink and default.audio.source entries of \
                the graph's default metadata object, each tied to the node of that name, or \
                reported as naming no node the graph holds. The xrun count is the profiler's \
                own counter and is reported as not read when the profiler gave no driver \
                cycle. Then comes the audio part of the health summary: Playback and recording \
                are each working when the graph is running a device, present when it holds \
                one that is idle or suspended, and absent when the graph was read and holds \
                none. Nothing is played, no stream is opened and no sound is recorded. Whether \
                sound reaches a listener is not measured here: That is `dsisee audio stream`, \
                which listens on a sink's monitor, with `dsido audio play`, which plays a \
                marked sound into the sink. The records hold the user and host name and \
                process ids, as every dump of the graph does.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "audio stream",
        aliases: &[],
        category: Category::Audio,
        summary: "Listen on a sink's monitor: Formats, buffers, timing, markers heard",
        syntax: "audio stream [--duration <seconds>] [--node <node>] [--expect <count>] \
                 [--latency <frames>] [--out <file>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long to listen (default: 10).",
            ),
            (
                "--node <node>",
                "The sink to listen on: A node id, as `dsisee audio observe` lists it, or a node \
                 name. Default: The default sink, as the session manager picks it.",
            ),
            (
                "--expect <count>",
                "How many markers `dsido audio play` will play while this listens. Hearing \
                 fewer ends the command with exit code 1, and the capture says how many were \
                 expected.",
            ),
            (
                "--latency <frames>",
                "The buffer size to ask the graph for, in frames at 48 kHz (16 to 8192), as the \
                 stream's node.latency. Default: Not asked, which leaves it to the graph. A \
                 smaller buffer narrows the uncertainty of a marker's time and can change the \
                 graph's own cycle for every stream while this one is connected.",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsisee audio stream",
            "dsisee audio stream --duration 15 --expect 5 --out stream.json",
            "dsisee audio stream --node 57 --latency 256",
            "dsitell audio play.json stream.json",
        ],
        needs: "A running PipeWire daemon with a session manager, and a sink. A build with the \
                pipewire feature, which links libpipewire and is in `full` and not in \
                `portable`: In any other build the command is there, takes the same arguments, \
                and ends as not available with exit code 1, naming the feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Connects to the session's PipeWire daemon as any program does and makes one \
                capture stream with stream.capture.sink set, which the session manager links to \
                a sink's monitor: What arrives is what the sink plays. The stream offers one \
                format, 32-bit float samples at 48 kHz, one channel, and the stream's own \
                converter turns whatever the sink runs at into that. Recorded, each with the \
                time the instrument saw it: The connection, with the format offered as its \
                parameter object (SPA's numbers with their names beside them), the properties \
                the stream was made with and what it was pointed at; each format every sink of \
                the graph enumerates (node_param); each change of the stream's state; the \
                format the stream settled on (param_changed); the link the session manager \
                made, with the node at its other end, which says which sink is listened on; \
                and every buffer. A buffer's record holds its data blocks' description, how \
                many frames it carried, where in the stream its first frame is, and the \
                stream's time report as PipeWire fills it (pw_time: now, rate, ticks, delay, \
                queued, buffered, and the two buffer counts). It has up to three times, kept \
                apart: When the instrument dequeued it, on the instrument's clock; the now of \
                the time report, on the clock PipeWire reports; and the pts of the buffer's \
                header where the producer attached one. No duration is computed across the \
                two clocks. No sound is stored: The buffers are mapped, since the marker is \
                looked for in the samples, and each buffer's samples are handed to a detector \
                and let go, which keeps the last 4094 of them and nothing else. The marker is \
                the one `dsido audio play` plays, a 2047-chip maximum length sequence held two \
                samples a chip, and it is found by normalized correlation: 1 for the marker \
                alone at any volume, and counted at 0.25 or above, which is the marker up to \
                12 dB below whatever else plays. Each marker found is a record of kind derived \
                (marker_detected) with the frame its first sample is at, the score, and a \
                time: The arrival of the buffer that holds that frame plus the frame's offset \
                in the buffer at 48 kHz. The record says that this is how the time was worked \
                out and that it is uncertain by one buffer period at worst, which it gives in \
                nanoseconds. A stream that settles on another rate is not searched and the \
                detector record says why: Nothing is resampled here. Two things the client \
                does not read are recorded as not read, with the reason, in the connection's \
                record: The graph's position, which reaches a stream as a raw pointer, and \
                the stream's clock read at the moment of a call. The command plays nothing \
                and changes no setting. PipeWire runs a sink while a stream is linked to its \
                monitor, as it does for any recorder, so a suspended sink is running while \
                this listens, which is why `dsisee observe` does not include this stream. \
                After the stream comes the audio part of the health summary of the capture: \
                The playback route is working when buffers arrived, and broken when the \
                stream was connected and none did (AUDIO-004), when fewer markers were heard \
                than --expect named (AUDIO-005), or when the stream failed (AUDIO-003). Either \
                of the first two also ends the command with exit code 1, after the capture is \
                written. The duration is the window asked for and does not count against the \
                global --timeout; a run that the limit or a signal ends writes what it \
                recorded. Start this before `dsido audio play` and let it run until after, \
                then pair the two captures with `dsitell audio`.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "observe",
        aliases: &[],
        category: Category::Combined,
        summary: "Run every dissector that may run and emit one capture",
        #[cfg(any(feature = "eis", feature = "capture"))]
        syntax: "observe [--allow-dialogs] [--dialog-timeout <seconds>] [--wake-portal | --wake-services] [--out <file>]",
        #[cfg(not(any(feature = "eis", feature = "capture")))]
        syntax: "observe [--wake-portal | --wake-services] [--out <file>]",
        #[cfg(any(feature = "eis", feature = "capture"))]
        args: &[
            (
                "--allow-dialogs",
                "Also run the dissectors that show a permission dialog. Without it they are \
                 listed as skipped.",
            ),
            (
                "--dialog-timeout <seconds>",
                "With --allow-dialogs: longest wait for a dialog to be answered (default: 120; \
                 0 for no limit).",
            ),
            (
                "--wake-portal",
                "If the portal is not running, ask D-Bus to start it, and record that the \
                 instrument did and how long it took.",
            ),
            (
                "--wake-services",
                "If a service this command reads is started on demand and is not running (the \
                 portal, a desktop's display configuration service), ask D-Bus to start it, \
                 and record that the instrument did and how long it took.",
            ),
            (
                "--out <file>",
                "Also write the capture, as JSON, to this file.",
            ),
        ],
        #[cfg(not(any(feature = "eis", feature = "capture")))]
        args: &[
            (
                "--wake-portal",
                "If the portal is not running, ask D-Bus to start it, and record that the \
                 instrument did and how long it took.",
            ),
            (
                "--wake-services",
                "If a service this command reads is started on demand and is not running (the \
                 portal, a desktop's display configuration service), ask D-Bus to start it, \
                 and record that the instrument did and how long it took.",
            ),
            (
                "--out <file>",
                "Also write the capture, as JSON, to this file.",
            ),
        ],
        examples: &[
            "dsisee observe",
            "dsisee observe --out capture.json",
            "dsisee --json observe | dsitell health",
        ],
        needs: "Nothing in particular: it reports what it finds, and says what it could not look \
                at.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Reads which transports the session has (a Wayland socket, a session bus, the \
                system bus, pw-dump and pw-profiler on PATH), then walks its list of dissectors. \
                Each declares three gates: whether it shows a permission dialog, needs \
                privilege, or has side effects. By default only a dissector with none of the \
                three is run. In order: compositor identity and libei install (always); logind \
                (system bus); the Wayland registry (Wayland socket); the portal, read once \
                (session bus), and started first if it is not running and --wake-portal or \
                --wake-services was given, which the capture then records; the PipeWire graph (pw-dump); the PipeWire profiler, for 2 \
                seconds (pw-profiler); and the two capture protocols, ext-image-copy-capture and \
                wlr-screencopy, three frames or two seconds of each output the compositor \
                advertises, one output after the other (capture feature, Wayland socket); the \
                one a compositor does not advertise is listed as not available, and with more \
                than one output the health summary and `dsitell timing` give each output's \
                frames beside the frames of all. \
                Then the clipboard and the outputs, read as they are: The two data-control \
                dissectors, which record what the selection and the primary selection offer and \
                read no content (clipboard feature, Wayland socket); wl_output with xdg-output, \
                wlr-output-management and kde_output_device_v2 (outputs feature, Wayland \
                socket); and the display \
                configuration of GNOME and of KDE (session bus), each called only when its bus \
                name has an owner. A name with no owner is recorded with whether D-Bus lists \
                it as activatable, since such a service is normally started on demand, and is \
                listed as not available; with --wake-services the service is started first, \
                which the capture records with how long it took. \
                Three dissectors show a dialog, so each is listed as skipped with that reason \
                unless --allow-dialogs is given, and with the flag three dialogs appear, one \
                after the other. The last of them (clipboard and eis features) opens a \
                RemoteDesktop session with the clipboard asked for, records whether the \
                portal's answer says the clipboard is enabled, and ends it. The screen cast dissector (capture feature) opens a ScreenCast \
                portal session for a monitor with the cursor embedded, records its steps and \
                the streams the portal answers with, reads each stream for three buffers or \
                two seconds where the build has the pipewire feature, and ends it; a build \
                without that feature has no PipeWire client, so the stream is recorded as \
                not read, with the reason. The libei \
                connection dissector (eis feature) records for 5 seconds after a person \
                approves. The capture lists every dissector with its gates and one of six \
                outcomes: ran, skipped, not available, refused, failed or timed out, with its \
                record count, the reason and how long it took, followed by every record. No \
                interpretation is added: no classification and no assumed value. The command \
                exits 0 once the capture is written, whatever the outcomes in it. The one \
                exception is the global --timeout running out, or an interrupt or a \
                termination signal: The capture is still written, with what finished; the \
                dissector that was running is asked to stop and marked cut_short_by, with its \
                records when it handed them back within three seconds and as timed out when it \
                did not; those whose turn had not come are listed as timed out with the same \
                mark; and the command exits 2 for the limit, 130 or 143 for a signal. The \
                windows the dissectors record for (two seconds each for the profiler and the \
                capture routes, five for libei) are not counted against the limit. With --json the capture is then the only document on \
                standard output, and the reason is on standard error. The capture \
                names the machine and boot whose clock the arrival times were read from, when \
                observation started and ended on that clock, and the CPU time the instrument's \
                own process had used. --out writes it to a file, which is what `dsitell` reads; \
                the text output is a summary and holds no records. \
                docs/reference/capture-format.md describes every field. The records hold user \
                names, session ids, the host name and process ids: review a capture before \
                sharing it, or share what `dsitell bundle` makes of it.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "check",
        aliases: &[],
        category: Category::Combined,
        summary: "Run observe, then print the health summary of that capture",
        #[cfg(any(feature = "eis", feature = "capture"))]
        syntax: "check [--allow-dialogs] [--dialog-timeout <seconds>] [--wake-portal | --wake-services] [--out <file>]",
        #[cfg(not(any(feature = "eis", feature = "capture")))]
        syntax: "check [--wake-portal | --wake-services] [--out <file>]",
        #[cfg(any(feature = "eis", feature = "capture"))]
        args: &[
            (
                "--allow-dialogs",
                "Also run the dissectors that show a permission dialog. Without it they are \
                 listed as skipped.",
            ),
            (
                "--dialog-timeout <seconds>",
                "With --allow-dialogs: longest wait for a dialog to be answered (default: 120; \
                 0 for no limit).",
            ),
            (
                "--wake-portal",
                "If the portal is not running, ask D-Bus to start it, and record that the \
                 instrument did and how long it took.",
            ),
            (
                "--wake-services",
                "If a service this command reads is started on demand and is not running (the \
                 portal, a desktop's display configuration service), ask D-Bus to start it, \
                 and record that the instrument did and how long it took.",
            ),
            (
                "--out <file>",
                "Also write the capture and its health summary, as JSON, to this file.",
            ),
        ],
        #[cfg(not(any(feature = "eis", feature = "capture")))]
        args: &[
            (
                "--wake-portal",
                "If the portal is not running, ask D-Bus to start it, and record that the \
                 instrument did and how long it took.",
            ),
            (
                "--wake-services",
                "If a service this command reads is started on demand and is not running (the \
                 portal, a desktop's display configuration service), ask D-Bus to start it, \
                 and record that the instrument did and how long it took.",
            ),
            (
                "--out <file>",
                "Also write the capture and its health summary, as JSON, to this file.",
            ),
        ],
        examples: &[
            "dsisee check",
            "dsisee check --out capture.json",
            "dsisee --json check",
        ],
        needs: "Nothing in particular: it reports what it finds, and says what it could not look \
                at.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The one-command case. It takes the capture `observe` takes, with the same \
                dissectors, the same gates and the same options, and then reads that capture \
                with the code behind `dsitell health`: each function's state, the routes for \
                capture and input, and the findings, every statement with the records it rests \
                on. It adds no verdict of its own, and the summary is of the capture just \
                taken, never of anything else. It reads and records only: no dialog appears \
                unless --allow-dialogs is given. The text output is the `observe` summary \
                followed by the health summary. With --json, and in the --out file, the \
                document is the capture with a `health` member beside the records; `dsitell` \
                reads that file as the capture it is. If --timeout runs out, the capture and \
                the summary of what finished are still printed and written, and the command \
                exits 2, as `observe` does. Otherwise the command exits 0 once the summary is \
                printed, whatever the summary says, as `observe` does. For an exit code that \
                follows the summary, or a JUnit report, run `dsitell health` on the file.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "help",
        aliases: &[],
        category: Category::Info,
        summary: "Show command help (this output)",
        syntax: "help [command]",
        args: &[(
            "[command]",
            "A command (\"portal diagnose\") for its full help, or a group (\"portal\") for \
             that group's commands.",
        )],
        examples: &[
            "dsisee help",
            "dsisee help portal",
            "dsisee help portal diagnose",
        ],
        needs: "Nothing.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Without an argument, lists all commands grouped by category. With a command \
                name, shows its syntax, arguments, examples, notes, what it needs and its \
                gates. A command that this build was compiled without is not listed.",
        layer: None,
        maturity: None,
    },
];

fn help_pages() -> HelpPages {
    HelpPages {
        bin: BIN,
        commands: COMMANDS,
        full_help,
    }
}

/// Compact command summary appended to `dsisee --help`.
fn after_help() -> String {
    let mut out = String::with_capacity(4096);
    out.push_str("COMMANDS:\n");
    out.push_str(
        "  dsisee reads and records. No command here injects input or changes a setting.\n",
    );
    out.push_str(
        "  Run `dsisee help` for full documentation or `dsisee help <cmd>` for details.\n\n",
    );

    out.push_str(&help::command_table(COMMANDS));

    out.push_str("GATES:\n");
    out.push_str("  [dialog]   the desktop asks a person for permission before the command\n");
    out.push_str("             can continue. Every other command runs unattended.\n\n");

    out.push_str("CAPTURES:\n");
    out.push_str("  Every command here takes a capture: a header naming the clock, what the\n");
    out.push_str("  session offered, each dissector's outcome, and the records. --json prints\n");
    out.push_str("  it on standard output; --out <file> writes the same JSON to a file, with\n");
    out.push_str("  or without --json. `dsitell` reads captures and nothing else.\n\n");

    out.push_str(cli::SESSION_WATCH_HELP);
    out.push_str(cli::MACHINE_STATE_HELP);
    out.push_str(cli::TIME_LIMITS_HELP);
    out.push_str(cli::EXIT_CODES_HELP);

    out.push_str("EXAMPLES:\n");
    out.push_str("  dsisee portal diagnose\n");
    out.push_str("  dsisee --json pipewire diagnose\n");
    out.push_str("  dsisee session logind\n");
    out.push_str("  dsisee input routes\n");
    out.push_str("  dsisee observe --out capture.json\n");
    out.push_str("  dsisee check\n");

    out
}

/// Full help listing for `dsisee help`.
fn full_help() -> String {
    let mut out = String::with_capacity(4096);
    out.push_str("dsisee - watch how programs see and control a Linux desktop\n\n");
    out.push_str(
        "Usage: dsisee [--json] [--out <file>] [--verbose] [--timeout <s>] [--junit <file>] \
         <command>\n",
    );
    out.push_str("Run `dsisee --help` for global flags. Run `dsisee help <cmd>` for details.\n");
    out.push_str("─────────────────────────────────────────────────────────────────────\n\n");

    out.push_str(&help::command_listing(COMMANDS));

    out.push_str("dsisee reads and records; it never injects input or changes a setting.\n");
    out.push_str(cli::SESSION_WATCH_LINE);
    out.push_str(cli::MACHINE_STATE_LINE);
    out.push_str("[dialog] marks a command that needs a person to approve a permission dialog.\n");
    out.push_str(cli::EXIT_CODES_LINE);

    out
}

pub async fn run_cli() {
    let cli = Cli::parse();
    cli::init_tracing(&cli.flags);
    let case_name = junit_case_name(&cli.command);
    // The command's future holds a whole protocol session, so it lives on the heap.
    let bounds = Bounds::of(&cli.flags);
    // A command that records for a window, makes a long run or drives the
    // machine has the display session followed meanwhile, so that its
    // capture says when the session was locked or idle.
    bounds.window.watch_session();
    // The same commands record the machine's state at both ends, so that a
    // capture holds what the machine and the compositor spent meanwhile.
    bounds.window.read_machine(cli.flags.machine_every);
    let command = Box::pin(dispatch(&cli, &bounds));
    let limited_by = limited_by(&cli.command);
    cli::exit_with_outcome(BIN, &cli.flags, &bounds, case_name, limited_by, command).await;
}

/// Who holds a command to `--timeout`. A command that records for a window,
/// or runs several dissectors, holds itself to it, because it has a capture
/// to write when the limit runs out or a signal arrives. One that reads once
/// is left to the runner.
fn limited_by(command: &Command) -> LimitedBy {
    match command {
        Command::Observe(_)
        | Command::Check(_)
        | Command::Output { .. }
        | Command::Audio { .. } => LimitedBy::Command,
        Command::Portal {
            action: PortalAction::Probe(_),
        }
        | Command::Pipewire {
            action: PipewireAction::Probe(_),
        } => LimitedBy::Command,
        #[cfg(feature = "capture")]
        Command::Capture { .. } => LimitedBy::Command,
        #[cfg(feature = "clipboard")]
        Command::Clipboard {
            action: ClipboardAction::Observe(_),
        } => LimitedBy::Command,
        #[cfg(feature = "input")]
        Command::Input {
            action: InputAction::Witness(_),
        } => LimitedBy::Command,
        #[cfg(feature = "eis")]
        Command::Input {
            action: InputAction::Capture(_),
        }
        | Command::Eis {
            action: EisAction::Probe(_) | EisAction::Observe(_),
        } => LimitedBy::Command,
        _ => LimitedBy::Runner,
    }
}

async fn dispatch(cli: &Cli, bounds: &Bounds) -> Result<()> {
    let sink = &CaptureSink {
        json: cli.flags.json,
        out: cli.out.clone(),
        shareable: false,
    };
    match &cli.command {
        Command::Portal { action } => match action {
            PortalAction::Diagnose(args) => portal::run_diagnose(BIN, args, sink).await,
            PortalAction::Probe(args) => portal::run_probe(BIN, args, sink, bounds).await,
        },
        Command::Pipewire { action } => match action {
            PipewireAction::Diagnose => pipewire_graph::run(BIN, sink).await,
            PipewireAction::Probe(args) => pipewire_profiler::run(BIN, args, sink, bounds).await,
        },
        Command::Wayland { action } => match action {
            WaylandAction::Diagnose => compositor::run(BIN, sink).await,
            WaylandAction::Protocols => wayland_registry::run(BIN, sink).await,
        },
        Command::Session { action } => match action {
            SessionAction::Logind(args) => {
                crate::dissect::session::logind::run(BIN, args, sink).await
            }
            SessionAction::RemoteDesktop => {
                crate::dissect::session::remote_desktop_interface::run(BIN, sink).await
            }
        },
        Command::Input { action } => match action {
            InputAction::Routes => crate::dissect::input::routes::run(BIN, sink).await,
            #[cfg(feature = "input")]
            InputAction::Witness(args) => {
                crate::dissect::input::witness::run(BIN, args, sink, bounds).await
            }
            #[cfg(feature = "eis")]
            InputAction::Capture(args) => {
                crate::dissect::input::input_capture::run(BIN, args, false, sink, bounds).await
            }
        },
        Command::Eis { action } => match action {
            EisAction::Diagnose(args) => libei_install::run_diagnose(BIN, args, sink).await,
            #[cfg(feature = "eis")]
            EisAction::Probe(args) => {
                crate::dissect::input::eis::run_probe(BIN, args, sink, bounds).await
            }
            #[cfg(feature = "eis")]
            EisAction::Observe(args) => {
                crate::dissect::input::eis::run(BIN, args, sink, bounds).await
            }
        },
        #[cfg(feature = "capture")]
        Command::Capture { action } => match action {
            CaptureAction::Probe(args) => {
                crate::dissect::capture::route::run_probe(BIN, args, sink, bounds).await
            }
            CaptureAction::Observe(args) => {
                crate::dissect::capture::route::run(BIN, args, sink, bounds).await
            }
        },
        Command::Output { action } => match action {
            OutputAction::Observe(args) => {
                crate::dissect::output::observe::run(BIN, args, sink, bounds).await
            }
        },
        Command::Audio { action } => match action {
            AudioAction::Observe => audio::run(BIN, sink, bounds).await,
            AudioAction::Stream(args) => audio::stream::run(BIN, args, sink, bounds).await,
        },
        Command::Clipboard { action } => match action {
            ClipboardAction::Routes => crate::dissect::clipboard::routes::run(BIN, sink).await,
            #[cfg(feature = "clipboard")]
            ClipboardAction::Observe(args) => {
                crate::dissect::clipboard::route::run(BIN, args, sink, bounds).await
            }
        },
        Command::Observe(args) => {
            let budget = bounds.working_time();
            let options = observe_options(args, bounds, sink.json);
            let capture = observe::observe(BIN, &options, &budget).await;
            if !sink.emit(&capture)? {
                observe::print_summary(&capture);
            }
            // The capture is written either way. A limit that ran out, or a
            // signal, is still a command that did not finish its job.
            observe::shortfall(&capture, &budget).map_or(Ok(()), Err)
        }
        Command::Check(args) => {
            let budget = bounds.working_time();
            let options = observe_options(args, bounds, sink.json);
            let capture = observe::observe(BIN, &options, &budget).await;
            // The same reading `dsitell health` gives of this capture. Nothing
            // is added to it here.
            let summary = health::interpret(&capture);
            if !sink.emit(&Checked {
                capture: &capture,
                health: &summary,
            })? {
                observe::print_checked(&capture, &summary);
            }
            observe::shortfall(&capture, &budget).map_or(Ok(()), Err)
        }
        Command::Help { command } => help::print_help(&help_pages(), command),
    }
}

/// The test case name written to a `JUnit` report for this command.
fn junit_case_name(command: &Command) -> &'static str {
    match command {
        Command::Portal { action } => match action {
            PortalAction::Diagnose(_) => "portal-diagnose",
            PortalAction::Probe(_) => "portal-probe",
        },
        Command::Pipewire { action } => match action {
            PipewireAction::Diagnose => "pipewire-diagnose",
            PipewireAction::Probe(_) => "pipewire-probe",
        },
        Command::Wayland { action } => match action {
            WaylandAction::Diagnose => "wayland-diagnose",
            WaylandAction::Protocols => "wayland-protocols",
        },
        Command::Session { action } => match action {
            SessionAction::Logind(_) => "session-logind",
            SessionAction::RemoteDesktop => "session-remote-desktop",
        },
        Command::Input { action } => match action {
            InputAction::Routes => "input-routes",
            #[cfg(feature = "input")]
            InputAction::Witness(_) => "input-witness",
            #[cfg(feature = "eis")]
            InputAction::Capture(_) => "input-capture",
        },
        Command::Eis { action } => match action {
            EisAction::Diagnose(_) => "eis-diagnose",
            #[cfg(feature = "eis")]
            EisAction::Probe(_) => "eis-probe",
            #[cfg(feature = "eis")]
            EisAction::Observe(_) => "eis-observe",
        },
        #[cfg(feature = "capture")]
        Command::Capture { action } => match action {
            CaptureAction::Probe(_) => "capture-probe",
            CaptureAction::Observe(_) => "capture-observe",
        },
        Command::Output { action } => match action {
            OutputAction::Observe(_) => "output-observe",
        },
        Command::Audio { action } => match action {
            AudioAction::Observe => "audio-observe",
            AudioAction::Stream(_) => "audio-stream",
        },
        Command::Clipboard { action } => match action {
            ClipboardAction::Routes => "clipboard-routes",
            #[cfg(feature = "clipboard")]
            ClipboardAction::Observe(_) => "clipboard-observe",
        },
        Command::Observe(_) => "observe",
        Command::Check(_) => "check",
        Command::Help { .. } => "help",
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;
    use crate::help_core::HelpCategory as _;

    #[test]
    fn no_help_text_says_a_dissector_is_missing_where_one_is_registered() {
        let found = help::outgrown::in_help(COMMANDS);
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    #[test]
    fn every_command_the_parser_accepts_is_documented() {
        let parsed = help::parser_command_names(&Cli::command());
        let documented: Vec<String> = help::all_command_names(COMMANDS)
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(parsed, documented);
    }

    #[test]
    fn every_documented_command_has_help_and_an_example() {
        for doc in COMMANDS {
            let text = help::command_help(BIN, COMMANDS, doc.name).unwrap();
            assert!(text.contains("GATES:"), "{}", doc.name);
            assert!(!doc.examples.is_empty(), "{}", doc.name);
            assert!(Category::ORDER.contains(&doc.category), "{}", doc.name);
        }
    }

    #[test]
    fn no_command_here_changes_the_machine() {
        // dsisee's promise. A command with side effects belongs in dsido.
        for doc in COMMANDS {
            assert!(!doc.side_effects, "{}", doc.name);
            assert!(!doc.needs_privilege, "{}", doc.name);
        }
    }

    #[test]
    fn a_command_that_records_for_a_window_holds_itself_to_the_limit() {
        let limited = |line: &[&str]| limited_by(&Cli::try_parse_from(line).unwrap().command);
        // One that reads once is left to the runner.
        for line in [
            &["dsisee", "portal", "diagnose"][..],
            &["dsisee", "wayland", "protocols"],
            &["dsisee", "input", "routes"],
            &["dsisee", "clipboard", "routes"],
        ] {
            assert_eq!(limited(line), LimitedBy::Runner, "{line:?}");
        }
        for line in [
            &["dsisee", "observe"][..],
            &["dsisee", "check"],
            &["dsisee", "portal", "probe"],
            &["dsisee", "pipewire", "probe"],
            &["dsisee", "output", "observe"],
            &["dsisee", "audio", "observe"],
            &["dsisee", "audio", "stream"],
        ] {
            assert_eq!(limited(line), LimitedBy::Command, "{line:?}");
        }
        #[cfg(feature = "input")]
        assert_eq!(
            limited(&["dsisee", "input", "witness", "--duration", "75"]),
            LimitedBy::Command
        );
        #[cfg(feature = "input")]
        assert_eq!(
            limited(&["dsisee", "input", "witness", "--markers"]),
            LimitedBy::Command
        );
        #[cfg(feature = "capture")]
        assert_eq!(
            limited(&["dsisee", "capture", "probe", "--read-markers"]),
            LimitedBy::Command
        );
        #[cfg(feature = "clipboard")]
        assert_eq!(
            limited(&["dsisee", "clipboard", "observe"]),
            LimitedBy::Command
        );
    }

    #[test]
    fn the_stream_on_a_sinks_monitor_is_a_command_of_every_build() {
        // One without the PipeWire client takes the same arguments.
        assert!(Cli::try_parse_from(["dsisee", "audio", "stream"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "dsisee",
                "audio",
                "stream",
                "--duration",
                "15",
                "--node",
                "alsa_output.example",
                "--expect",
                "5",
                "--latency",
                "256",
            ])
            .is_ok()
        );
        // The level is the driver's to choose, and playing is dsido's.
        assert!(Cli::try_parse_from(["dsisee", "audio", "stream", "--level", "-40"]).is_err());
        assert!(Cli::try_parse_from(["dsisee", "audio", "play"]).is_err());
    }

    #[cfg(all(
        feature = "eis",
        feature = "capture",
        feature = "input",
        feature = "kernel",
        feature = "clipboard",
        feature = "outputs"
    ))]
    #[test]
    fn the_manual_is_as_stored() {
        crate::manual::assert_as_stored("dsisee", &Cli::command());
    }

    #[test]
    fn the_command_line_parses() {
        Cli::command().debug_assert();
        assert!(Cli::try_parse_from(["dsisee", "portal", "diagnose", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["dsisee", "help", "portal", "diagnose"]).is_ok());
        assert!(Cli::try_parse_from(["dsisee", "eis", "inject"]).is_err());
        assert!(Cli::try_parse_from(["dsisee", "eis", "replay"]).is_err());
        assert!(Cli::try_parse_from(["dsisee", "eis", "diagnose", "--connect"]).is_err());
        assert!(Cli::try_parse_from(["dsisee", "observe"]).is_ok());
        // The portal is woken only on request, by the commands that read it.
        for command in [
            &["portal", "diagnose"][..],
            &["portal", "probe"],
            &["observe"],
            &["check"],
        ] {
            let mut line = vec!["dsisee"];
            line.extend(command);
            line.push("--wake-portal");
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
            // The flag that covers every service started on demand is taken
            // wherever the older one is, and the two together.
            let last = line.len() - 1;
            line[last] = "--wake-services";
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
            line.push("--wake-portal");
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
        }
        assert!(Cli::try_parse_from(["dsisee", "session", "logind", "--wake-portal"]).is_err());
        assert!(Cli::try_parse_from(["dsisee", "session", "logind", "--wake-services"]).is_err());
        // The outputs command reads no portal, so it has only the one flag.
        assert!(Cli::try_parse_from(["dsisee", "output", "observe", "--wake-services"]).is_ok());
        assert!(Cli::try_parse_from(["dsisee", "output", "observe", "--wake-portal"]).is_err());
        // The capture commands take each route by name, in a build that has them.
        for route in ["auto", "ext-image-copy", "wlr-screencopy", "portal"] {
            assert_eq!(
                Cli::try_parse_from(["dsisee", "capture", "probe", "--route", route]).is_ok(),
                cfg!(feature = "capture"),
                "{route}"
            );
        }
        assert!(
            Cli::try_parse_from(["dsisee", "capture", "observe", "--route", "pipewire"]).is_err()
        );
        assert!(Cli::try_parse_from(["dsisee", "check"]).is_ok());
        // --out goes with any command that takes a capture, on either side of it.
        assert!(Cli::try_parse_from(["dsisee", "observe", "--out", "c.json"]).is_ok());
        assert!(Cli::try_parse_from(["dsisee", "--out", "c.json", "portal", "diagnose"]).is_ok());
        assert!(Cli::try_parse_from(["dsisee", "check", "--out", "c.json", "--json"]).is_ok());
        // The dialog flag exists exactly when the build has a dialog dissector.
        assert_eq!(
            Cli::try_parse_from(["dsisee", "observe", "--allow-dialogs"]).is_ok(),
            cfg!(any(feature = "eis", feature = "capture"))
        );
        // The portal route's flags go with the capture commands and no others.
        for command in ["probe", "observe"] {
            assert_eq!(
                Cli::try_parse_from([
                    "dsisee",
                    "capture",
                    command,
                    "--allow-dialogs",
                    "--dialog-timeout",
                    "30",
                    "--source-types",
                    "monitor,window",
                    "--cursor-mode",
                    "metadata",
                ])
                .is_ok(),
                cfg!(feature = "capture"),
                "{command}"
            );
        }
        assert!(
            Cli::try_parse_from(["dsisee", "capture", "observe", "--cursor-mode", "both"]).is_err()
        );
        assert!(Cli::try_parse_from(["dsisee", "observe", "--cursor-mode", "hidden"]).is_err());
        // The clipboard and output commands that read are here, and the ones
        // that set are not.
        assert!(Cli::try_parse_from(["dsisee", "clipboard", "routes"]).is_ok());
        assert!(Cli::try_parse_from(["dsisee", "output", "observe", "--duration", "5"]).is_ok());
        assert!(Cli::try_parse_from(["dsisee", "audio", "observe"]).is_ok());
        for route in ["auto", "ext-data-control", "wlr-data-control", "portal"] {
            assert_eq!(
                Cli::try_parse_from([
                    "dsisee",
                    "clipboard",
                    "observe",
                    "--read",
                    "--mime",
                    "text/plain",
                    "--mime",
                    "text/html",
                    "--keep-content",
                    "16",
                    "--route",
                    route,
                ])
                .is_ok(),
                cfg!(feature = "clipboard"),
                "{route}"
            );
        }
        assert!(Cli::try_parse_from(["dsisee", "clipboard", "set"]).is_err());
        assert!(Cli::try_parse_from(["dsisee", "output", "set", "--scale", "2"]).is_err());
        assert!(Cli::try_parse_from(["dsisee", "audio", "play"]).is_err());
    }

    #[test]
    fn a_portal_session_takes_a_kind_a_persist_mode_and_a_token_file() {
        // A restore token is asked for with a mode and kept in a file, on the
        // commands that open a portal session.
        for command in [["capture", "observe"], ["capture", "probe"]] {
            assert_eq!(
                Cli::try_parse_from([
                    "dsisee",
                    command[0],
                    command[1],
                    "--route",
                    "portal",
                    "--session",
                    "remote-desktop",
                    "--source-types",
                    "virtual",
                    "--persist",
                    "permanent",
                    "--restore-token",
                    "cast.token",
                ])
                .is_ok(),
                cfg!(feature = "capture"),
                "{command:?}"
            );
        }
        for command in ["probe", "observe"] {
            assert_eq!(
                Cli::try_parse_from([
                    "dsisee",
                    "eis",
                    command,
                    "--persist",
                    "transient",
                    "--restore-token",
                    "rd.token",
                ])
                .is_ok(),
                cfg!(feature = "eis"),
                "{command}"
            );
        }
        assert!(
            Cli::try_parse_from(["dsisee", "capture", "observe", "--persist", "forever"]).is_err()
        );
        assert!(Cli::try_parse_from(["dsisee", "observe", "--restore-token", "x"]).is_err());
    }
}
