//! dsido application: the driving tool.
//!
//! dsido's commands change the machine: They inject input into the live
//! desktop, replace what the clipboard holds, change an output's mode,
//! present frames on the screen at a rate of their own, and play a sound. Keeping them in their own program is what lets `dsisee`
//! promise it changes nothing.
//!
//! Input goes in over three routes, each a command group of its own, and
//! every one takes the same action words: `key`, `text`, `click`, `move` and
//! `scroll`. Each command writes a capture of what it sent.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::capture::CaptureSink;
use crate::cli::{self, Bounds, GlobalFlags};
use crate::help::{self, Category, CommandDoc, HelpPages};

const BIN: &str = "dsido";

/// Drive a Linux desktop: inject input into the live session. Every command here changes the machine.
#[derive(Parser)]
#[command(
    name = "dsido",
    version,
    disable_help_subcommand = true,
    after_help = crate::dsido::after_help()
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
    #[cfg(feature = "eis")]
    #[command(about = "Input through libei and the RemoteDesktop portal")]
    Eis {
        #[command(subcommand)]
        action: EisAction,
    },
    #[cfg(feature = "input")]
    #[command(about = "Input through the wlroots virtual keyboard and pointer")]
    Wlr {
        #[command(subcommand)]
        action: WlrAction,
    },
    #[cfg(feature = "kernel")]
    #[command(about = "Input through a kernel uinput device, by way of the dsido-uinput helper")]
    Kernel {
        #[command(subcommand)]
        action: KernelAction,
    },
    #[cfg(feature = "eis")]
    #[command(
        name = "input-capture",
        about = "The InputCapture portal, enabled: Barriers that take the pointer"
    )]
    InputCapture {
        #[command(subcommand)]
        action: InputCaptureAction,
    },
    #[cfg(feature = "clipboard")]
    #[command(about = "The clipboard: Put marked content on it and record who asks for it")]
    Clipboard {
        #[command(subcommand)]
        action: ClipboardAction,
    },
    #[cfg(feature = "outputs")]
    #[command(about = "Outputs: Change a mode, scale or transform, and put it back")]
    Output {
        #[command(subcommand)]
        action: OutputAction,
    },
    #[cfg(feature = "input")]
    #[command(
        about = "The screen: Present marked frames at a rate, for capture to have change to see"
    )]
    Screen {
        #[command(subcommand)]
        action: ScreenAction,
    },
    #[command(about = "Audio: Play a marked sound into a sink, to time it to its monitor")]
    Audio {
        #[command(subcommand)]
        action: AudioAction,
    },
    #[command(about = "Load: Keep processors busy or hold memory, recorded, to measure under")]
    Load {
        #[command(subcommand)]
        action: LoadAction,
    },
    #[command(about = "The session: Hold an idle inhibitor, so a long run is not locked away")]
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },
    #[command(about = "Show command help: all commands, one group, or one command")]
    Help {
        /// A command ("eis inject") or a group ("eis")
        command: Vec<String>,
    },
}

#[derive(Subcommand)]
enum LoadAction {
    #[command(about = "Keep a number of threads busy for a time, and record what they got done")]
    Cpu(crate::drive::load::LoadCpuArgs),
    #[command(about = "Allocate memory, write to all of it, and hold it for a time")]
    Memory(crate::drive::load::LoadMemoryArgs),
}

#[derive(Subcommand)]
enum SessionAction {
    #[command(
        about = "Take the idle inhibitors of logind and the session, hold them, and record each step"
    )]
    Inhibit(crate::drive::session_inhibit::SessionInhibitArgs),
}

#[derive(Subcommand)]
enum AudioAction {
    #[command(about = "Play a short marked sound into a sink and record each buffer written")]
    Play(crate::drive::audio_play::AudioPlayArgs),
}

#[cfg(feature = "input")]
#[derive(Subcommand)]
enum ScreenAction {
    #[command(about = "Open a window that presents a marked frame at a requested rate")]
    Animate(crate::drive::screen_animate::ScreenAnimateArgs),
}

#[cfg(feature = "outputs")]
#[derive(Subcommand)]
enum OutputAction {
    #[command(about = "Test a change of an output, apply it, hold it, and restore the state")]
    Set(crate::drive::output_set::OutputSetArgs),
}

#[cfg(feature = "clipboard")]
#[derive(Subcommand)]
enum ClipboardAction {
    #[command(about = "Make marked content the selection, hold it, and record each read of it")]
    Set(crate::drive::clipboard_set::ClipboardSetArgs),
}

#[cfg(feature = "eis")]
#[derive(Subcommand)]
enum EisAction {
    #[command(about = "Inject a key, text, a click, a pointer motion or a scroll")]
    Inject(crate::drive::eis_inject::EisInjectArgs),
    #[command(about = "Send the action an injection capture recorded again")]
    Replay(crate::drive::eis_inject::EisReplayArgs),
}

#[cfg(feature = "eis")]
#[derive(Subcommand)]
enum InputCaptureAction {
    #[command(about = "Open an InputCapture session, enable it, and record each activation")]
    Enable(crate::dissect::input::input_capture::InputCaptureArgs),
}

#[cfg(feature = "input")]
#[derive(Subcommand)]
enum WlrAction {
    #[command(about = "Inject a key, text, a click, a pointer motion or a scroll")]
    Inject(crate::drive::wlr_inject::WlrInjectArgs),
    #[command(about = "Send the action an injection capture recorded again")]
    Replay(crate::drive::wlr_inject::WlrReplayArgs),
}

#[cfg(feature = "kernel")]
#[derive(Subcommand)]
enum KernelAction {
    #[command(about = "Inject a key, text, a click, a pointer motion or a scroll")]
    Inject(crate::drive::kernel_inject::KernelInjectArgs),
    #[command(about = "Send the action an injection capture recorded again")]
    Replay(crate::drive::kernel_inject::KernelReplayArgs),
}

/// The arguments every route's `inject` takes, in the order the help lists
/// them.
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
macro_rules! action_args {
    ($($more:expr),* $(,)?) => {
        &[
            (
                "<key|text|click|move|scroll|touch>",
                "What to inject. The words mean the same on every route.",
            ),
            (
                "[value]",
                "key: The key's name, which is one character of the US layout (a, A, ?, 5) or \
                 one of esc, enter, tab, space, backspace, delete, insert, home, end, pageup, \
                 pagedown, up, down, left, right, f1 to f12, leftshift, rightshift, leftctrl, \
                 rightctrl, leftalt, rightalt, leftmeta, rightmeta, capslock, menu, pause, \
                 sysrq, scrolllock. text: The text to type. touch: The gesture, tap or drag. \
                 click, move and scroll take no value.",
            ),
            (
                "--at <x,y>",
                "click: Move the pointer to this position first. move: Move it there. Without \
                 --at a click happens where the pointer is. touch tap: Where the finger goes \
                 down and comes up. touch drag: Where it goes down.",
            ),
            (
                "--to <x,y>",
                "touch drag: Where the finger comes up, inside --extent.",
            ),
            (
                "--steps <n>",
                "touch drag: How many motions the straight way from --at to --to is sent as, 1 \
                 to 1000 (default: 10).",
            ),
            (
                "--step-ms <ms>",
                "touch drag: How long after each motion the next step is sent, 1 to 1000 \
                 (default: 10).",
            ),
            (
                "--by <dx,dy>",
                "move: A relative motion. scroll: Wheel notches; positive is right and down.",
            ),
            (
                "--button <left|right|middle>",
                "click: The button (default: left).",
            ),
            (
                "--extent <w,h>",
                "The area --at is in (default: 1920,1080). A position outside it is refused.",
            ),
            (
                "--wait-witness <duration>",
                "Send nothing until a `dsisee input witness` window says it has the keyboard \
                 focus, for this long at most, as 20s or 2m. When none has it by then nothing is \
                 sent and the command exits 1.",
            ),
            $($more,)*
            (
                "--out <file>",
                "Also write the capture to this file.",
            ),
        ]
    };
}

/// What every route's notes end with.
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
macro_rules! shared_notes {
    ($route:literal) => {
        concat!(
            $route,
            " key presses and releases one key, with Shift held when the name is a character \
             that needs it. text types each character as the key that produces it on a US \
             layout, from one table every route shares; a character with no key in it is \
             skipped and reported, and a text with no key at all is an error. click presses and \
             releases a button, after an absolute motion when --at is given. move is one \
             absolute or one relative motion. scroll is wheel notches on each axis that has \
             any. touch is one finger on a touchscreen: tap puts it down at --at, holds it 30 \
             ms and lifts it; drag puts it down at --at, moves it to --to along a straight \
             line in --steps motions, each a frame of its own with --step-ms after it (10 ms \
             unless the line says otherwise, so a drag is never written in one burst), and \
             lifts it there. Several fingers at once \
             are not in the vocabulary: Every touch is one touch point, whose number each \
             step carries all the same (touch_id, 0). The steps are touch_down, touch_motion \
             and touch_up, and each is followed by the route's own frame, as every step is. \
             The command writes a capture: The action, each step as it was sent with the \
             instrument's time before the request (requested) and after it was written (sent) \
             and the protocol's own time where it has one, and a keymap record that says whose \
             keymap decides what the keys produce. The steps are numbered, which is what \
             `dsitell loop` pairs with the events `dsisee input witness` records. The command \
             does not check that the desktop received or acted on anything. Exit code 2 for an \
             action that is not well formed. A touch goes where a route has a touchscreen for it. `eis inject`: Through libei's ei_touchscreen. The portal session then selects the touchscreen with the keyboard and the pointer (devices 7 in the place of 3), the seat is asked for the touchscreen capability, and a touch's position is laid over the device's regions, since the protocol's text has a touch that goes down outside them discarded with its later motions: --extent is scaled onto the bounding box of the regions (regions_bounds of device_used), so a position keeps its share of the way across, and a line whose --extent is that box's own size sends what it names. Each touch_down and touch_motion record holds where it was sent (sent_x, sent_y), whether that is inside a region (in_region) and which (region), and how it was placed (placed); a device that announced no region is sent the position as given and in_region is false. A position in no region raises INPUT-013. An absolute pointer's position is sent as given, as before; devices_granted records what Start answered with beside what was selected. A session that was not granted the touchscreen, or among whose devices none announced the interface within 10 seconds, ends as not available and says which of the two it was; with no device resumed at all it is a time-out, as for any other action. A session for any other action selects and binds what it always did. A compositor gives its seat the touch capability a little after the touchscreen device is resumed (on GNOME Shell 48.7, 5.3 ms after the first touch step was requested, so that step reached no window), so the device starts emulating and is then given --settle-ms (default 200, at most 5000) before the first touch step is requested; the settle is a record of its own (settle, with settle_ms and two stamps, settle_started and settle_ended). With --wait-witness it is not given the settle: It waits instead, as below. `kernel inject`: Through a device of its own kind that the helper creates, a touchscreen in the kernel's multitouch protocol B with ten slots (ABS_MT_SLOT, ABS_MT_TRACKING_ID, ABS_MT_POSITION_X and ABS_MT_POSITION_Y over the extent, BTN_TOUCH and the property INPUT_PROP_DIRECT) and nothing of a keyboard or a pointer; a slot is a touch point's number, and each contact gets a tracking id of its own. The two position axes are made with a resolution of 4 units a millimeter, so the device has a size, and device_created lists every absolute axis with its lowest and highest value and its resolution (axes), which is what a reader of the device is told. A touch needs an extent of at least 2 each way, since an axis from 0 to 0 has no range. Each run of the command makes a device of its own and removes it, and the first contact of every device is tracking id 0 in slot 0. A touch_mapping record follows device_created: The range the two position axes advertise (advertised_x, advertised_y), each end of the touch with its axis value, which is the position of --extent itself, and its share of the way across each axis (x_share, y_share), and output as not read, since which output a desktop maps a touchscreen to is the desktop's to decide and a uinput device names none. The device is given --settle-ms before the first step and --settle-after-ms after the last, and device_destroyed holds four stamps of it (first_event, last_event, destroy_requested, destroyed) with frames_written and kept_after_last_event_ns, so a capture shows how long a reader had to find the device and to take its last events. The settle is a record of its own (settle, with settle_ms and two stamps, settle_started and settle_ended, the helper's readings), and the first step is requested only after it, so that neither the settle nor the device's creation is in any figure of a step. The exchange with the helper is dsido-uinput-v4: A request of dsido-uinput-v1, dsido-uinput-v2 or dsido-uinput-v3 is refused by its name, so a dsido and a helper of two builds are not run together. `wlr inject`: Not at all. The route's two protocols create a virtual keyboard and a virtual pointer and neither sends a touch, so a touch is refused as not available before anything is opened, with the action on record. A touch that had no touchscreen to go through raises INPUT-012, and decides nothing about the route as a way for keys and the pointer. With --wait-witness the command first waits for a `dsisee input witness` window to say it has the keyboard focus, by the note each leaves under XDG_RUNTIME_DIR/lamco-dsi-tools, looked at every 50 ms, and opens nothing of its route before. The wait is recorded as witness_wait with two stamps of its own, wait_started and observed, the limit, how many witnesses left a note and whether one had the focus; it ends before the action is recorded and before any step is requested, so no figure of a step and no figure of `dsitell loop` holds it, and it does not count against --timeout. When no witness has the focus by the end of the wait nothing is sent, since keys sent then go to whatever has it: The capture holds the wait, the injector is listed as not available with that reason, the health summary raises INPUT-011 and says nothing of the route, and the exit code is 1. For a touch through libei or the kernel route --wait-witness also waits before the first touch step, for as long at most: On libei after the touchscreen device starts emulating, and on the kernel route after the device's settle, with the helper holding the first step until dsido gives it the go-ahead. It waits until a witness's note says its seat has the touch capability and the witness holds a wl_touch, which the witness writes anew each time its seat says what it has, once the request for wl_touch is flushed. That wait is recorded as touch_wait, with wait_started and observed, the limit, how many witnesses left a note and whether one said so (touch); the first touch step is requested after it, so no figure of a step holds it. Steps are sent when it ends either way, and `dsitell loop` says what the seat had. A replay takes no such wait."
        )
    };
}

/// What every route's `replay` notes say.
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
macro_rules! replay_notes {
    ($route:literal) => {
        concat!(
            "Reads the capture a `dsido eis inject`, `dsido wlr inject` or `dsido kernel \
             inject` wrote, takes the action its `action` record holds (the word, the key or \
             text or position, for a touch its gesture with both ends of a drag, its count \
             of motions and the time after each, and the extent) and sends that action again ",
            $route,
            " The capture may come from any route and any machine: The steps of an action are \
             planned from the action alone, from the one table every route shares, so the same \
             action is the same steps, with the same pauses between them. What is replayed is \
             the stimulus. What the desktop does with it is whatever this desktop does, and \
             the times of the new capture are this run's own. The command reads nothing else \
             from the old capture: Not its steps, not its times, not its keymap. It writes a \
             capture exactly as `inject` does, whose `action` record also has `replay_of`: The \
             route the replayed capture came through, the version that wrote it and when it \
             was closed. The old file's name is not recorded. Taken with `dsisee input \
             witness`, the two captures of the original and the two of the replay give \
             `dsitell loop` two closed loops, and `dsitell compare` and `dsitell matrix` set \
             captures of the replay on several desktops side by side. Exit code 2 for a file \
             that is not a capture, holds no injection, or holds more than one action."
        )
    };
}

/// dsido's command registry, rendered through the shared `help` formatters.
static COMMANDS: &[CommandDoc] = &[
    #[cfg(feature = "eis")]
    CommandDoc {
        name: "eis inject",
        aliases: &[],
        category: Category::Input,
        summary: "Inject input through libei and the RemoteDesktop portal",
        syntax: "eis inject <key|text|click|move|scroll|touch> [value] [--at <x,y>] [--to <x,y>] [--steps <n>] [--step-ms <ms>] [--by <dx,dy>] \
                 [--button <b>] [--extent <w,h>] [--settle-ms <ms>] [--dialog-timeout <seconds>] \
                 [--persist <mode>] [--restore-token <file>] [--out <file>] [--wait-witness <duration>]",
        args: action_args!(
            (
                "--settle-ms <ms>",
                "For a touch without --wait-witness: How long the touchscreen device is given \
                 after it starts emulating before the first touch step (default: 200, at most \
                 5000). A compositor gives its seat the touch capability a little after the \
                 device is resumed.",
            ),
            (
                "--dialog-timeout <seconds>",
                "Longest wait for the permission dialog to be answered (default: 120; 0 for no \
                 limit).",
            ),
            (
                "--persist <none|transient|permanent>",
                "Ask the portal to keep the permission, for as long as this program runs \
                 (transient) or until it is revoked (permanent), which has it answer Start \
                 with a restore token. Needs --restore-token. Default: none.",
            ),
            (
                "--restore-token <file>",
                "The file a restore token is kept in. A token it holds is sent with the \
                 session, and a token the portal answers with is written to it, mode 0600. A \
                 capture never holds a token's text, only its length and its SHA-256.",
            )
        ),
        examples: &[
            "dsido eis inject key enter",
            "dsido eis inject text \"Hello, world\"",
            "dsido eis inject click --at 640,400",
            "dsido eis inject move --by 40,-10",
            "dsido eis inject scroll --by 0,3",
            "dsido eis inject touch tap --at 640,400",
            "dsido eis inject touch drag --at 100,200 --to 500,100 --steps 20 --out drag.json",
            "dsido --json eis inject key a --out inject.json",
            "dsido eis inject key a --persist permanent --restore-token rd.token",
        ],
        needs: "The session bus, a portal whose RemoteDesktop interface is version 2 or later, \
                a compositor that supports ConnectToEIS, and a person at the desktop to approve \
                the dialog. Built with the eis feature.",
        permission_dialog: true,
        needs_privilege: false,
        side_effects: true,
        notes: shared_notes!(
            "A portal that is not running is started for this command: It looks first, records \
             what it found as frontend_before, asks D-Bus to start the portal as a step of its \
             own (activate_portal, apart from connect_portal), and says so in its output. It \
             then creates a RemoteDesktop portal session for keyboard and pointer, starts it \
             (which shows the dialog), calls ConnectToEIS and completes the libei handshake as \
             a sender. A device announced at version 3 or later of ei_device is resumed by a \
             compositor on libeis only after the client has answered its done with the ready \
             request, so the command sends that request for each such device and records \
             that it did, as device_ready_sent, with the device's name, its \
             ei_device_version and two stamps, requested and sent. A compositor hands out \
             several devices, so the command waits up to 10 \
             seconds until a resumed device has each interface the action needs, and sends \
             each step to a device that has it, one libei frame for a step, stamped with the \
             frame's own timestamp. The compositor's keymap decides what a key produces; the \
             keyboard device announces it as a file descriptor, which is recorded as announced \
             and not read, so on a layout other than US the text that appears differs. \
             Absolute positions are sent as given, and the regions of the absolute device are \
             recorded so that a reader can tell where they are. The wait for the dialog is \
             bounded by --dialog-timeout and does not count against the global --timeout; a \
             declined dialog is reported as refused. The session is closed when the steps are \
             sent. With --persist the session asks the portal to keep the permission, and the restore \
             token Start then answers with is written to the --restore-token file, mode 0600; \
             with a file that holds a token, the token is sent with SelectDevices, and is \
             used up by being sent. The devices_requested record holds persist_mode, \
             restore_token_sent and the token's length and SHA-256, never its text, and \
             restore_token_issued holds what Start answered with and whether it was stored. \
             Whether the dialog was skipped is judged from how long Start took, under one \
             second being read as no dialog, which is an assumption of this tool and is said \
             to be one (findings PORTAL-009 and PORTAL-010). The keyboard device's keymap is announced as a file descriptor with a size. It is read, through a duplicate of the descriptor and up to 1 MiB, to record two things of it in the keymap record: Its SHA-256, and the name its own text gives its symbols (as pc+de+inet(evdev)), by which a layout can be told without an XKB library. A keymap whose text names no symbols tells no layout, and none is worked out from its keys. Nothing else of the keymap is kept, and the keys sent stay those of a US layout whatever it says."
        ),
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "eis")]
    CommandDoc {
        name: "eis replay",
        aliases: &[],
        category: Category::Input,
        summary: "Send a recorded action again through libei and the RemoteDesktop portal",
        syntax: "eis replay <capture> [--settle-ms <ms>] [--dialog-timeout <seconds>] \
                 [--persist <mode>] [--restore-token <file>] [--out <file>]",
        args: &[
            (
                "<capture>",
                "The capture a `dsido <route> inject --out` wrote. Its action is sent again.",
            ),
            (
                "--settle-ms <ms>",
                "For a touch: How long the touchscreen device is given after it starts \
                 emulating before the first touch step (default: 200, at most 5000).",
            ),
            (
                "--dialog-timeout <seconds>",
                "Longest wait for the permission dialog to be answered (default: 120; 0 for no \
                 limit).",
            ),
            (
                "--persist <none|transient|permanent>",
                "Ask the portal to keep the permission, for as long as this program runs \
                 (transient) or until it is revoked (permanent), which has it answer Start \
                 with a restore token. Needs --restore-token. Default: none.",
            ),
            (
                "--restore-token <file>",
                "The file a restore token is kept in. A token it holds is sent with the \
                 session, and a token the portal answers with is written to it, mode 0600. A \
                 capture never holds a token's text, only its length and its SHA-256.",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido eis replay inject.json --out replayed.json",
            "dsido --json eis replay sway-inject.json",
        ],
        needs: "An injection capture, and everything `eis inject` needs: The session bus, a \
                portal whose RemoteDesktop interface is version 2 or later, a compositor that \
                supports ConnectToEIS, and a person at the desktop to approve the dialog. Built \
                with the eis feature.",
        permission_dialog: true,
        needs_privilege: false,
        side_effects: true,
        notes: replay_notes!(
            "through libei, as `eis inject` sends one: The portal session, the dialog, \
             ConnectToEIS, and one libei frame for each step. --persist and --restore-token do \
             here what they do for `eis inject`: The session asks for a restore token and \
             sends the one the file holds. A touch is given --settle-ms before its first step, \
             as `eis inject` gives it without --wait-witness."
        ),
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "input")]
    CommandDoc {
        name: "wlr inject",
        aliases: &[],
        category: Category::Input,
        summary: "Inject input through the wlroots virtual keyboard and pointer",
        syntax: "wlr inject <key|text|click|move|scroll|touch> [value] [--at <x,y>] [--to <x,y>] [--steps <n>] [--step-ms <ms>] [--by <dx,dy>] \
                 [--button <b>] [--extent <w,h>] [--wait-witness <duration>] [--layout \
                 <layout[,variant]>] [--out <file>]",
        args: action_args!((
            "--layout <layout[,variant]>",
            "The keyboard layout to upload and to type a text on, by its XKB name: us, gb, de \
             or fr (default: us). A layout no table was generated for is refused.",
        )),
        examples: &[
            "dsido wlr inject key enter",
            "dsido wlr inject text \"Hello, world\"",
            "dsido wlr inject click --at 640,400 --extent 1280,720",
            "dsido wlr inject scroll --by 0,-2",
            "dsido wlr inject text hello --wait-witness 20s --out inject.json",
            "dsido wlr inject text 'Grüße' --layout de --out inject.json",
        ],
        needs: "A Wayland display whose compositor advertises zwp_virtual_keyboard_manager_v1 \
                (for key and text) or zwlr_virtual_pointer_manager_v1 (for click, move and \
                scroll), which wlroots compositors such as Sway do and GNOME and KDE do not. \
                Built with the input feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: shared_notes!(
            "Connects to the Wayland display as a client and binds only the manager the action \
             needs, so a compositor with one of the two still serves the actions that one \
             covers; a manager that is not advertised is reported as not available. No dialog \
             is shown and nobody is asked. A virtual keyboard has no keymap until its client \
             uploads one, so the command uploads the US layout (rules evdev, model pc105, \
             layout us) as an XKB keymap the compositor compiles, and records the text it \
             uploaded: The keys then produce what the shared table says whatever layout the \
             desktop's own keyboards use. The compositor does not work out a virtual \
             keyboard's modifier state from its keys, so the command sends it, which is the \
             modifiers step around a key that needs Shift. Absolute positions are sent with \
             the extent, which is how the protocol scales them to the output. Each request \
             carries the instrument's clock in milliseconds as its time. Neither protocol has \
             an event, so a refusal arrives as a protocol error: A round trip after the \
             devices are created and one after the last step bring it back, and `unauthorized` \
             on the keyboard is reported as refused. Each round trip has 10 seconds. One the \
             compositor does not answer is recorded as round_trip_unanswered and reported as \
             timed out, with exit code 2; after the last step that means the steps were \
             written and nothing shows the compositor read them. With --layout the keymap that is uploaded is that layout's, by the same include names with its symbols in the place of the US ones (pc+de+inet(evdev) for de), and a text is typed with the keys the layout has its characters on: z and y change places on de, a and q on fr, the pound sign is Shift and 3 on gb. The key of each character comes from a table generated from xkeyboard-config's symbols files by scripts/make-layout-tables.py, which compiles the keymap with xkbcomp and gives each keysym its character from xorgproto's keysymdef.h; the generated file states the versions, and nothing in it is written from memory. A character on the layout's third level is typed with the right Alt key held, and one on the fourth with Shift too, each followed by the modifier state it makes. A character the layout cannot type is refused: It is left out, the rest is typed, and the action record names it with its code point and why, which is that the layout has no key for it, or has it only on a dead key (the circumflex on de), which types nothing by itself; no sequence of keys is composed for an accented letter. That raises INPUT-007. The action record has layout and key_table, and the keymap record the layout's name. A layout with a variant, as de,nodeadkeys, is refused until a table is generated for it. The libei and kernel routes take no --layout: There the compositor's layout decides, and a text is sent as the keys of a US layout."
        ),
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "input")]
    CommandDoc {
        name: "wlr replay",
        aliases: &[],
        category: Category::Input,
        summary: "Send a recorded action again through the wlroots virtual keyboard and pointer",
        syntax: "wlr replay <capture> [--out <file>]",
        args: &[
            (
                "<capture>",
                "The capture a `dsido <route> inject --out` wrote. Its action is sent again.",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido wlr replay inject.json --out replayed.json",
            "dsido --json wlr replay gnome-inject.json",
        ],
        needs: "An injection capture, and everything `wlr inject` needs: A Wayland display \
                whose compositor advertises the virtual keyboard or the virtual pointer \
                manager the action uses. Built with the input feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: replay_notes!(
            "through the wlroots virtual keyboard and pointer, as `wlr inject` sends one, \
             with the US keymap that command uploads."
        ),
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "kernel")]
    CommandDoc {
        name: "kernel inject",
        aliases: &[],
        category: Category::Input,
        summary: "Inject input through a kernel uinput device",
        syntax: "kernel inject <key|text|click|move|scroll|touch> [value] [--at <x,y>] [--to <x,y>] [--steps <n>] [--step-ms <ms>] [--by <dx,dy>] \
                 [--button <b>] [--extent <w,h>] [--helper <path>] [--elevate-with <program>] \
                 [--settle-ms <ms>] [--settle-after-ms <ms>] [--wait-witness <duration>] \
                 [--out <file>]",
        args: action_args!(
            (
                "--helper <path>",
                "The helper program (default: dsido-uinput in the directory dsido is in).",
            ),
            (
                "--elevate-with <program>",
                "Start the helper with this program, for example sudo. Without it the helper \
                 runs as the user dsido runs as.",
            ),
            (
                "--settle-ms <ms>",
                "How long the new device is given before the first step (default: 500, at most \
                 5000). A desktop reads a device only once udev has announced it.",
            ),
            (
                "--settle-after-ms <ms>",
                "How long the device is kept after the last step before it is removed \
                 (default: 250, at most 5000). A reader takes the last events when it next \
                 reads the device, and a device that is gone by then has taken them with it.",
            ),
        ),
        examples: &[
            "dsido kernel inject key enter",
            "dsido kernel inject text hello --elevate-with sudo",
            "dsido kernel inject click --at 640,400 --extent 1920,1080",
            "dsido kernel inject move --by 40,-10 --settle-ms 800",
            "dsido kernel inject touch tap --at 640,400 --elevate-with sudo",
            "dsido kernel inject touch drag --at 100,200 --to 500,100 --out drag.json",
            "dsido kernel inject touch drag --at 100,200 --to 500,100 --steps 20 --step-ms 16 \
             --settle-ms 1500 --settle-after-ms 500",
        ],
        needs: "The dsido-uinput helper, a kernel with uinput (/dev/uinput), and the right to \
                open that node for writing, which is root's by default. Built with the kernel \
                feature.",
        permission_dialog: false,
        needs_privilege: true,
        side_effects: true,
        notes: shared_notes!(
            "dsido opens nothing itself. It starts the helper dsido-uinput, hands it the steps \
             as one line of JSON, and records what the helper reports. The helper is the only \
             program of the toolkit that opens /dev/uinput. Privilege is checked by trying: \
             The helper first reports who it runs as and the node's owner and mode, then opens \
             the node, and the kernel decides. A user who may not open it gets a refusal that \
             names the user, the owner and the mode; a machine with no /dev/uinput gets not \
             available. The helper changes no permission, loads no kernel module, asks for no \
             password, takes no path or command from its request, bounds everything in it, and \
             refuses to run set-user-ID. dsido never raises its own rights: --elevate-with \
             names the program that starts the helper, and that program asks whatever it asks. \
             The helper creates one device named `dsido virtual input` with only what the \
             steps need (a whole keyboard for keys; buttons with the relative axes, the wheels \
             or the absolute axes for the pointer), waits --settle-ms, writes each step, \
             waits --settle-after-ms, and removes the device. The input reaches every program that reads input devices, \
             the compositor among them, whose active layout decides what a key produces; \
             nothing on this route can read that layout, and the keymap record says so. The \
             two times of a step are the helper's readings of the clock dsido reads; the \
             kernel's own time for the event does not come back to the writer."
        ),
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "kernel")]
    CommandDoc {
        name: "kernel replay",
        aliases: &[],
        category: Category::Input,
        summary: "Send a recorded action again through a kernel uinput device",
        syntax: "kernel replay <capture> [--helper <path>] [--elevate-with <program>] \
                 [--settle-ms <ms>] [--settle-after-ms <ms>] [--out <file>]",
        args: &[
            (
                "<capture>",
                "The capture a `dsido <route> inject --out` wrote. Its action is sent again.",
            ),
            (
                "--helper <path>",
                "The helper program (default: dsido-uinput in the directory dsido is in).",
            ),
            (
                "--elevate-with <program>",
                "Start the helper with this program, for example sudo. Without it the helper \
                 runs as the user dsido runs as.",
            ),
            (
                "--settle-ms <ms>",
                "How long the new device is given before the first step (default: 500, at most \
                 5000).",
            ),
            (
                "--settle-after-ms <ms>",
                "How long the device is kept after the last step before it is removed \
                 (default: 250, at most 5000).",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido kernel replay inject.json --elevate-with sudo --out replayed.json",
            "dsido --json kernel replay inject.json",
        ],
        needs: "An injection capture, and everything `kernel inject` needs: The dsido-uinput \
                helper, a kernel with uinput (/dev/uinput), and the right to open that node \
                for writing, which is root's by default. Built with the kernel feature.",
        permission_dialog: false,
        needs_privilege: true,
        side_effects: true,
        notes: replay_notes!(
            "through a uinput device the dsido-uinput helper creates, as `kernel inject` \
             sends one. It reaches every program that reads input devices, whatever session \
             it is started from."
        ),
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "eis")]
    CommandDoc {
        name: "input-capture enable",
        aliases: &[],
        category: Category::Input,
        summary: "Open an InputCapture session, enable it, and record each activation",
        syntax: "input-capture enable [--duration <seconds>] [--capabilities <list>] \
                 [--dialog-timeout <seconds>] [--out <file>]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long the session stays enabled (default: 15).",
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
            "dsido input-capture enable",
            "dsido input-capture enable --duration 30 --out input-capture.json",
        ],
        needs: "The session bus, a portal that exports InputCapture (GNOME and KDE do; wlroots \
                compositors do not), and a person at the desktop to approve the dialog and to \
                move the pointer across an edge. Built with the eis feature.",
        permission_dialog: true,
        needs_privilege: false,
        side_effects: true,
        notes: "Input in the other direction: Toward a program. It opens the session `dsisee \
                input capture` opens, with the same records (the version, the capabilities, \
                the zones, a barrier on each edge of every zone and the portal's answer to \
                each), and then does what dsisee does not: It takes the session's libei socket \
                with ConnectToEIS and calls Enable. From then until the duration ends, the \
                pointer is taken from the desktop when it crosses a barrier. Each time, the \
                portal's Activated signal is recorded with its activation id, the barrier that \
                was crossed and the cursor position, and the command calls Release at once, so \
                the input is the desktop's again within one round trip and nobody is left \
                without a pointer. Enable, Release and the closing Disable are each recorded \
                with when they were asked and when the portal answered, and Deactivated, \
                Disabled and ZonesChanged as they arrive. The libei socket is held and not \
                read: The captured events themselves are not recorded. The session is \
                disabled and closed before the command returns.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "clipboard")]
    CommandDoc {
        name: "clipboard set",
        aliases: &[],
        category: Category::Clipboard,
        summary: "Make marked content the selection, hold it, and record each read of it",
        syntax: "clipboard set [text] [--primary] [--size <bytes>] [--mime <type>]... \
                 [--hold <seconds>] [--route <route>] [--allow-dialogs] [--out <file>]",
        args: &[
            (
                "[text]",
                "The text to put on the clipboard. Default: A marker this command makes up, \
                 different on every run.",
            ),
            (
                "--primary",
                "Set the primary selection, which a middle click pastes, and not the \
                 clipboard. Not for the portal route.",
            ),
            (
                "--size <bytes>",
                "Make the content this many bytes long, by repeating it, to time the transfer \
                 of a large selection (at most 67108864).",
            ),
            (
                "--mime <type>",
                "A mime type to offer the content as. May be given more than once. Default: \
                 text/plain;charset=utf-8, text/plain, UTF8_STRING, STRING and TEXT.",
            ),
            (
                "--hold <seconds>",
                "How long to hold the selection (default: 10). It ends when the command does.",
            ),
            (
                "--keep-content <bytes>",
                "Also store the first bytes of the content in the capture (default: 0).",
            ),
            (
                "--route <auto|ext-data-control|wlr-data-control|portal>",
                "The route to use. Default: auto, the data-control protocol the compositor \
                 advertises, and the portal when it advertises neither and --allow-dialogs is \
                 given.",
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
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido clipboard set --out set.json",
            "dsido clipboard set \"Hello, world\" --hold 30",
            "dsido clipboard set --size 1048576 --hold 20 --out set.json",
            "dsido clipboard set --route portal --allow-dialogs",
        ],
        needs: "A Wayland session whose compositor offers ext_data_control_manager_v1 or \
                zwlr_data_control_manager_v1. Or, for the portal route, the session bus, a \
                portal that exports Clipboard and RemoteDesktop, a person at the desktop to \
                answer the dialog, and a build that also has the eis feature. Built with the \
                clipboard feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: "Replaces what the clipboard holds, which is why it is here and not in dsisee. \
                What was there belonged to another client and is not put back; the action \
                record says which mime types it offered. The command picks the route as \
                `dsisee clipboard observe` does and says which and why. Through a \
                data-control protocol it creates a source that offers the mime types, makes it \
                the first seat's selection (set_selection, with the time it was asked and the \
                time it was written to the display), and holds it for --hold seconds, since a \
                selection lives as long as the client that owns it. Each time a reader asks \
                for the content the compositor sends the source a pipe: That send event is \
                recorded with when it arrived, how many bytes were written and when the write \
                was done. cancelled is recorded when another client takes the selection, and \
                ends the hold. Through the portal route it opens a RemoteDesktop session with \
                the clipboard asked for, which shows a permission dialog, calls SetSelection, \
                and answers each SelectionTransfer by writing the content into the pipe \
                SelectionWrite hands out, waiting on the pipe until the reader has taken \
                all of it, closing it, and calling SelectionWriteDone; each call has the \
                time it was asked and the time the portal answered. A session the portal \
                starts with the clipboard not enabled is reported as refused, with the \
                records of the session up to there. The capture holds the content's length \
                and its SHA-256 and never the content, unless --keep-content says how many \
                bytes to keep. The fingerprint is what `dsitell clipboard` finds the content \
                by in the capture of `dsisee clipboard observe --read`, which gives the time \
                from the selection being asked for to its content having arrived whole at a \
                watcher. The hold is the window asked for and does not count against the \
                global --timeout. The selection is given up when the command returns.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "outputs")]
    CommandDoc {
        name: "output set",
        aliases: &[],
        category: Category::Outputs,
        summary: "Test a change of an output, apply it, hold it, and restore the state",
        syntax: "output set [--output <name>] [--mode <WxH[@Hz]>] [--scale <factor>] \
                 [--transform <transform>] [--test-only] [--hold <seconds>] [--route <route>] \
                 [--persistent] [--out <file>]",
        args: &[
            (
                "-o, --output <name>",
                "The output to change, by the name its head, monitor or device has (for \
                 example DP-1; on GNOME the connector). Default: The first enabled output.",
            ),
            (
                "--mode <WxH[@Hz]>",
                "The mode to set, as WIDTHxHEIGHT or WIDTHxHEIGHT@HZ. It has to be a mode the \
                 output offers: With a rate, the mode of that size within half a hertz of it; \
                 without one, the preferred mode of that size, or the fastest.",
            ),
            (
                "--scale <factor>",
                "The scale to set, for example 1.5. On GNOME it stands for the scale the mode \
                 supports that is within 0.02 of it.",
            ),
            (
                "--transform <transform>",
                "The transform to set: normal, 90, 180, 270, flipped, flipped_90, flipped_180 \
                 or flipped_270.",
            ),
            (
                "--test-only",
                "Ask the desktop whether it would take the change, and apply nothing. KWin's \
                 protocol has no test, so there the command ends as not available.",
            ),
            (
                "--hold <seconds>",
                "How long to hold the change before the prior state is applied again \
                 (default: 5).",
            ),
            (
                "--route <auto|wlr|mutter|kde>",
                "The interface to change the output through. Default: auto, which is \
                 wlr-output-management where the compositor advertises it, \
                 kde_output_management_v2 where it advertises that, and Mutter's DisplayConfig \
                 where neither is advertised and its bus name has an owner.",
            ),
            (
                "--persistent",
                "GNOME route: Apply and restore with Mutter's method persistent (2), which \
                 writes the user's monitor configuration, in the place of temporary (1).",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido output set --scale 1.5 --test-only",
            "dsido output set --output DP-1 --mode 1920x1080@60 --out resize.json",
            "dsido output set --scale 2 --hold 10 --out scale.json",
            "dsido output set --route mutter --mode 1920x1080 --out gnome-resize.json",
            "dsido output set --route kde --scale 1.25 --hold 3 --out kwin-scale.json",
        ],
        needs: "One of three: A Wayland session whose compositor offers zwlr_output_manager_v1, \
                which wlroots compositors do; a session bus on which \
                org.gnome.Mutter.DisplayConfig has an owner, which is GNOME; or a compositor \
                that offers kde_output_management_v2 and its output devices, which is KWin. \
                Built with the outputs feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: "Changes an output of the live desktop, which is why it is here and not in \
                dsisee; with --test-only it changes nothing. At least one of --mode, --scale \
                and --transform is needed, and a line that names none, or a mode that is not \
                well formed, is a usage error. No two desktops change an output the same way, \
                so the command has three routes and one contract: The state is read and kept, \
                the change is tested where the interface has a test and applied only when the \
                test succeeded, it is held for --hold seconds with every event it causes \
                recorded, and then the state that was read first is applied again, whatever \
                happened in between: When the apply failed, and when the hold was ended by \
                the global --timeout, Ctrl-C or a termination signal, which is why those end \
                the hold and not the command. The state is read once more and recorded as \
                state_after with whether it is the state that was there first. The route is \
                read from the session and said with why, in the text output and under \
                summary.route in JSON; with no route the command exits 1 and names all three, \
                and a route named with --route is taken as named, its driver saying what is \
                missing. Every route writes the same members for what it asks: action, \
                state_before, test and apply with a purpose (test, apply or restore), each an \
                operation with the time it was asked, and state_after. The answers keep each \
                interface's own words. \
                \
                wlr-output-management (set-wlr-output): The command binds the output manager, \
                reads every head and mode up to the manager's done, builds a configuration \
                against the serial it was given that sets what was asked on one head and \
                names every other head as it is, and asks the compositor to test it. A test \
                answered with failed ends the command as refused, with nothing applied. A \
                configuration the compositor cancels, because the state changed under it, is \
                built again once on the new serial. The answers are configuration.succeeded, \
                failed or cancelled, and every head and mode event and the manager's done are \
                recorded as they arrive, which gives output.apply_to_head_event and \
                output.apply_to_done. \
                \
                Mutter's DisplayConfig (set-mutter-display-config): Nothing about the \
                interface is taken for granted. The command first reads the description the \
                running service gives of itself and holds the signatures of GetCurrentState \
                and ApplyMonitorsConfig in it against those of Mutter's published interface \
                file (recorded as interface_described); where they differ nothing is applied \
                and the command ends as refused (finding OUT-008). A bus name with no owner \
                is not called and nothing is started. It reads ApplyMonitorsConfigAllowed, \
                subscribes to MonitorsChanged, and calls GetCurrentState, whose answer is \
                recorded raw as current_state with its serial. The change is the whole \
                arrangement of logical monitors with one monitor's mode, or its logical \
                monitor's scale or transform, altered, and every other value as it was read, \
                each monitor's underscanning and color mode among them. It is sent with \
                ApplyMonitorsConfig and the method verify (0) first; an error in answer ends \
                the command as refused, with Mutter's own message and nothing applied. Then \
                it is sent with temporary (1), and never with persistent (2) unless \
                --persistent asks, in which case the restore uses it too. The answers are \
                configuration.returned or configuration.error, and every MonitorsChanged is a \
                monitors_changed record, which gives output.apply_to_monitors_changed. The \
                serial is read again before the restore, since it changes with every change. \
                A session that offers a monitor for lease is not changed. \
                \
                KWin (set-kde-output): The command binds kde_output_management_v2 at the \
                version the compositor advertises and never above 22, and the output devices \
                as `dsisee output observe` does, since a configuration names an output and a \
                mode by their objects. kde_output_configuration_v2 has no request that tests, \
                so the change is applied untested and the action record says so; --test-only \
                ends as not available. The answers are configuration.applied or \
                configuration.failed, with KWin's configuration.failure_reason before a \
                failure from version 12 of the protocol, and a failed apply is the finding \
                OUT-009. Every device and mode event is recorded as it arrives, which gives \
                output.apply_to_device_event. The prior state is put back by what the output \
                showed, its mode's size and rate, scale, transform and position, since KWin \
                may announce the modes anew under other numbers. \
                \
                On every route the capture gives output.test_to_answered where there is a \
                test, output.apply_to_answered and output.restore_to_answered. With `dsisee \
                output observe --duration` or a `dsisee capture observe` running meanwhile, \
                `dsitell timing` given the captures adds the time to the first wl_output or \
                xdg_output event an independent client received and to a capture stream \
                describing itself anew: A screen cast settling on a format again, or a \
                capture protocol asking for a buffer of another size. If the prior state \
                cannot be put back the command says so and exits 1, and state_before in the \
                capture holds what it was. A desktop that does not answer within 10 seconds \
                is reported as timed out. On the two Wayland routes the 10 seconds cover the \
                answer and the round trip after it, in which the events of the changed state \
                arrive: A compositor that answers and then goes quiet cannot hold the \
                command, and so cannot keep the restoring request from being written. Such a \
                round trip is recorded as round_trip_unanswered, and the answer stands. A \
                command that is ended while it waits for the answer to a test or an apply \
                stops waiting and sends the restoring request at once; it then waits for \
                that answer for 2 seconds at most, so the capture is always written. When \
                the answer has not come by then, state_after says the output is not known to \
                be restored, the command exits non-zero, and `dsitell health` raises OUT-004 \
                on the capture. --persistent on a route other than GNOME's is refused.",
        layer: None,
        maturity: None,
    },
    #[cfg(feature = "input")]
    CommandDoc {
        name: "screen animate",
        aliases: &[],
        category: Category::Capture,
        summary: "Open a window that presents a marked frame at a requested rate",
        syntax: "screen animate [--duration <seconds>] [--rate <hz>] [--pattern <pattern>] \
                 [--fullscreen] [--out <file>] [--soak <duration>] [--soak-cap <size>] [--soak-progress <duration>] [--output <name>] [--inhibit-idle]",
        args: &[
            (
                "-d, --duration <seconds>",
                "How long the window stays open and presents (default: 10). It is the window \
                 asked for and does not count against the global --timeout.",
            ),
            (
                "--rate <hz>",
                "Frames to present in a second, 1 to 240 (default: 60). Above the output's \
                 refresh rate the compositor replaces frames before it shows them, and says so \
                 in its feedback.",
            ),
            (
                "--pattern <marker|flash>",
                "What changes from one frame to the next beside the marker. marker (the \
                 default): Nothing, so a commit damages the marker's 216 by 216 pixels. flash: \
                 The whole window, between two dark shades, so a commit damages all of it.",
            ),
            (
                "--fullscreen",
                "Ask the compositor to make the window fill an output.",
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
                "--inhibit-idle",
                "Hold the idle inhibitors of logind and of the session's screen saver service \
                 while the window presents, as `dsido session inhibit` does, so that a long run \
                 is not locked away by the desktop's idle timer. Each step is recorded.",
            ),
        ],
        examples: &[
            "dsido screen animate --soak 10m --inhibit-idle --out animate.jsonl",
            "dsido screen animate --out animate.json",
            "dsido screen animate --rate 30 --duration 20 --out animate.json",
            "dsido screen animate --pattern flash --fullscreen --out animate.json",
            "dsitell glass animate.json capture.json",
            "dsido screen animate --soak 30m --out animate.jsonl",
            "dsido screen animate --output HDMI-A-1 --out animate.json",
        ],
        needs: "A Wayland display with wl_compositor, wl_shm and xdg_wm_base, which every \
                desktop compositor has. wp_presentation for the times frames were presented; \
                without it only the frame callbacks say a frame went out. Built with the input \
                feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: "Changes what the screen shows, on its own initiative and for as long as it \
                runs, which is why it is here and not in dsisee. A capture route delivers a \
                frame when the screen changes: A screen cast's stream has a variable frame \
                rate by its own format, and a copy with damage waits for damage. So a capture \
                probe of an idle screen gets a handful of frames and no distribution. This \
                is the change such a probe needs: Run it, and run `dsisee capture probe` \
                beside it. It opens one ordinary window, titled `dsido screen animate`, and \
                commits a frame for each tick of a schedule: Tick n is due n periods after the \
                first, where a period is one second divided by --rate. Each frame carries a \
                screen marker in the window's top left corner, a block that encodes the \
                frame's number, so that a capture taken with --read-markers can say which \
                frame each of its buffers shows. The marker is 9 by 9 cells, each one solid \
                black or white and 24 pixels of the window's buffer wide and high (smaller in \
                a window with less room, down to 6): A quiet zone of one light cell around a \
                block of 7 by 7, whose first and last rows are the finder (dark, light, three \
                dark, light, dark), whose first and last columns are dark rails, and whose 25 \
                inner cells carry, row by row with light for 1, one bit that says the \
                animation drew it, the frame's number modulo 65536 in 16 bits, and a CRC-8 \
                (polynomial 0x07, started at 0xFF) over the other 17 bits. Cells that large \
                and of those two colors survive scaling, color conversion and chroma \
                subsampling. Recorded: What was asked for (action); the window's own life as \
                the witness records it (window_requested, each configure with its states, \
                surface_enter and surface_leave); each commit, with the tick it is for, the \
                marker's counter, and two stamps on the instrument's clock, when the tick was \
                due (deadline) and when the commit was made (requested); each frame callback; \
                and each presentation feedback, presented with the time the compositor says \
                the frame was shown, on the clock the compositor names, and the refresh \
                period, or discarded for a frame a later commit replaced before it was shown. \
                Its own missed deadlines are records too (deadline_missed): A tick the \
                instrument reached more than a period late gets no frame, it and the ticks \
                passed with it are counted with the reason woke_late, and the schedule goes on \
                from the tick that is due next, so a late wake is never made up for with a \
                burst; a tick for which every buffer was still with the compositor is counted \
                with the reason no_free_buffer. The summary gives the commits, how many the \
                compositor presented and did not, the ticks missed by reason, the time from a \
                tick being due to its commit, the interval between presented frames on the \
                compositor's clock, and how many frames came more than one and a half refresh \
                periods after the one before. The window takes no input and binds no seat. \
                Keep the pointer and other windows off the marker while a capture reads it. \
                `dsitell glass` pairs the capture with one taken meanwhile with `dsisee \
                capture probe --read-markers`, and `dsitell timing` lists animation.\
                deadline_to_commit, animation.commit_interval and animation.\
                presented_interval. The window closes when the duration ends or when it is \
                closed; when the global --timeout, Ctrl-C or a termination signal ends the \
                command first, the capture of what was recorded until then is still written. With --soak the run lasts as long as --soak says and its capture is written to --out as a stream (one line of JSON for the header, one for each record as it is handed over, and one that closes it; docs/reference/capture-format.md), so that the command holds the records of one frame and a 64 KiB buffer in front of the file that is flushed after every hand-over. A run that is killed leaves the file without its closing line, which every reader accepts and says. The machine's state is recorded at the start and at the end as machine_state, as it is by every command that records for a window (`dsido --help` says what it holds). The run ends itself when the file reaches --soak-cap, with the closing line written, cut_short_by size_cap and exit code 1. In place of the command's summary it prints how the run ended and how many records of each member were written, since the records are in the file and not in memory; `dsitell timing <file> --series <figure>` and `dsitell health <file>` read it. With --output the window is made fullscreen on the output of that name: A client cannot place a window any other way, since an output is named only in the request for fullscreen. The outputs' names are read with one round trip before the window is mapped, the placement is recorded as placed_on_output with the output's name and global, and window_requested holds the name asked for. With --inhibit-idle the command first takes the idle inhibitors `dsido session inhibit` takes, logind's Inhibit for idle in block mode and org.freedesktop.ScreenSaver.Inhibit where a service of the session owns that name and its object declares the call, and gives them back when the window has closed, also when a signal or the time limit ended it; `dsido help session inhibit` says what each is and is not known to hold off. The records of it (inhibitor, inhibitor_names, inhibitor_announced, inhibitor_released) are in this capture under the animation's mechanism, in front of and behind the window's own, and a capture taken meanwhile lists the inhibitor in its display_session record. An inhibitor that could not be taken ends nothing: The animation runs, and the records say what each service answered. While the command runs the display session is followed, as for every command that records for a window (session-state records: display_session at the start and at the end, with how the session was found, and instrument_session where the command's own session is another, session_changed for each PropertiesChanged of the session, session_signal for Lock and Unlock, and the outputs' power where the compositor advertises wlr-output-power-management), so the capture says whether the session locked all the same.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "load cpu",
        aliases: &[],
        category: Category::Load,
        summary: "Keep a number of threads busy for a time, and record what they got done",
        syntax: "load cpu --workers <n> [--duration <duration>] [--out <file>]",
        args: &[
            (
                "--workers <n>",
                "How many threads to keep busy, 1 to 1024. One worker keeps one processor busy; \
                 as many as the machine has processors keep all of them busy.",
            ),
            (
                "-d, --duration <duration>",
                "How long the load lasts, as 30s, 5m or 1h (default: 30s). It is the window \
                 asked for and does not count against the global --timeout.",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido load cpu --workers 4 --duration 10m --out load.json",
            "dsido load cpu --workers 4 --duration 10m & dsisee capture observe --soak 5m --out loaded.jsonl",
            "dsitell compare idle.jsonl loaded.jsonl",
        ],
        needs: "Nothing but the machine: No display, no bus and no other program. /proc for the \
                machine's state, and XDG_RUNTIME_DIR for the note a capture taken meanwhile \
                reads. In every build.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: "Puts a load on the machine it runs on, which is why it is here and not in \
                dsisee: Every other program gets less of the processors while it runs. It \
                starts --workers threads, each of which counts in a plain loop and looks every \
                65536 steps whether it is to stop. No stress tool is called and nothing is \
                installed. The capture holds the action; machine_state at the start and at the \
                end, read from /proc (the processors listed in /proc/cpuinfo and those this \
                process may use, the load averages and runnable entities of /proc/loadavg, and \
                MemTotal, MemAvailable, MemFree and SwapFree of /proc/meminfo, each as it was \
                read or with why it was not); load_started; load_announced; one worker_ended \
                for each worker with both of its stamps and the steps it counted; and \
                load_ended with both stamps of the whole load, how it ended, the steps of all \
                workers, and the processor time the instrument's own process used for it \
                (instrument_cpu_ns, from the process CPU time clock). The steps say what the \
                threads got done and compare two runs of one build on one machine; they are no \
                unit of work. While the load runs, a note of it (its kind, workers, process and \
                start) is kept as a file under XDG_RUNTIME_DIR/lamco-dsi-tools and removed at \
                the end; a capture taken meanwhile by a command that records for a window lists \
                the notes whose process is still there in its own machine_state records, which is how a capture states \
                the load it was taken under, and `dsitell compare` sets the two beside each \
                other. Without XDG_RUNTIME_DIR the load still runs, and load_announced says \
                that no note was written. Ctrl-C, a termination signal and the time limit end \
                the load at once, and the capture is written with how it ended. Exit code 0 \
                when the load ran its length.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "load memory",
        aliases: &[],
        category: Category::Load,
        summary: "Allocate memory, write to all of it, and hold it for a time",
        syntax: "load memory --mb <megabytes> [--duration <duration>] [--out <file>]",
        args: &[
            (
                "--mb <megabytes>",
                "How much memory to allocate and write to, in megabytes of 1024 by 1024 bytes.",
            ),
            (
                "-d, --duration <duration>",
                "How long the memory is held, as 30s, 5m or 1h (default: 30s). It is the window \
                 asked for and does not count against the global --timeout.",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &["dsido load memory --mb 2048 --duration 5m --out memory.json"],
        needs: "Nothing but the machine. /proc/meminfo, which is read before anything is \
                allocated. In every build.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: "Takes memory away from every other program on the machine for as long as it \
                runs, which is why it is here and not in dsisee. It allocates --mb megabytes \
                in one piece and writes one byte to every 4096 bytes of it, so that the whole \
                of it is resident and not only reserved. A size larger than MemAvailable of \
                /proc/meminfo is refused before anything is allocated (exit code 1): Holding it \
                would push the machine into swap or its out-of-memory killer. A file that does \
                not say what is available refuses nothing. The capture holds the action; \
                machine_state at the start and at the end, as `load cpu` records it; \
                load_started with the bytes and pages written and two stamps, from asking for \
                the memory to its last page having been written; load_announced; and \
                load_ended with both stamps of the whole, how it ended, the pages read back at \
                the end, and the processor time the instrument's own process used. The note \
                under XDG_RUNTIME_DIR/lamco-dsi-tools is kept and removed as for `load cpu`. \
                Nothing is locked into memory, so the kernel may still swap the pages out; the \
                machine_state at the end says what was then free.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "session inhibit",
        aliases: &[],
        category: Category::Session,
        summary: "Take the idle inhibitors of logind and the session, hold them, and record each step",
        syntax: "session inhibit [--what idle] [--duration <duration>] [--out <file>]",
        args: &[
            (
                "--what <idle>",
                "What to hold off. idle (the default, and the only one built): The session \
                 being treated as idle, which is what a desktop locks and blanks on.",
            ),
            (
                "-d, --duration <duration>",
                "How long the inhibitors are held, as 90s, 30m or 2h (default: 10m). It is the \
                 window asked for and does not count against the global --timeout.",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido session inhibit --duration 15m --out inhibit.json",
            "dsido session inhibit --duration 15m & dsisee capture observe --route portal --soak 10m --out cast.jsonl",
            "dsitell health inhibit.json",
        ],
        needs: "The system bus with systemd-logind for one inhibitor, and the session bus with a \
                service that owns org.freedesktop.ScreenSaver for the other. Either alone is \
                enough for the command to run. No display, and in every build.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: "Changes how the machine behaves, which is why it is here and not in dsisee: For \
                as long as it runs, the session is asked not to be treated as idle. Two \
                interfaces are asked, because desktops honor different ones, and what each \
                answered is recorded. First logind, on the system bus: \
                org.freedesktop.login1.Manager.Inhibit with what `idle` and mode `block`, which \
                answers with a file descriptor that holds the lock while it is open. What that \
                lock holds off is logind's own: org.freedesktop.login1(5) of systemd 257 calls \
                it the automatic idle logic, which is the IdleAction of logind.conf, `ignore` \
                unless it was configured. The manual says nothing of a desktop's own lock or \
                blanking timer, so this command does not claim the lock stops one; its \
                inhibitor record holds logind's IdleAction, IdleActionUSec and, read after the \
                call, BlockInhibited, so a reader sees what the lock was set against. Second \
                the session bus: Seven names are looked up and only looked up \
                (org.freedesktop.ScreenSaver, org.freedesktop.PowerManagement.Inhibit, \
                org.gnome.SessionManager, org.gnome.ScreenSaver, \
                org.kde.Solid.PowerManagement.PolicyAgent, org.kde.screensaver and \
                org.xfce.ScreenSaver), and inhibitor_names records for each whether it had an \
                owner, the program that owned it by its process's name, and whether the bus \
                could start one. Only org.freedesktop.ScreenSaver is ever called, only when \
                something owns it (a call to a name with no owner would have the bus start a \
                service), and only at the first of /org/freedesktop/ScreenSaver and \
                /ScreenSaver whose own introspection document declares Inhibit as taking two \
                strings and answering with one unsigned number; the answer is a cookie, which \
                UnInhibit is called with at the end. Which program owns the name, and what it \
                does with the request, differs by desktop and is read from the bus at run time; \
                nothing of it is taken from a table. The capture holds the action; one \
                inhibitor record for each interface, with held, what the service answered and \
                both stamps of the call; inhibitor_names; inhibitor_announced; one \
                inhibitor_released for each lock given back, with both stamps; and \
                inhibit_ended with both stamps of the whole and how it ended. While the locks \
                are held, a note is kept as a file under XDG_RUNTIME_DIR/lamco-dsi-tools and \
                removed at the end; a capture taken meanwhile lists it in its display_session and \
                machine_state records (inhibitors_running), which is how a capture states the \
                inhibitor it was taken under. The display session is followed while it runs \
                (session-state records; the session the compositor runs in, also when the \
                command was started from a remote shell), so the same capture says whether it \
                locked, went idle or had an output switched off while a lock was held, which \
                raises SOAK-006 and is the one thing that shows whether a desktop honors either \
                lock. Ctrl-C, a termination signal and the time limit give the locks back at \
                once, and the capture is written with how it ended; a process that is killed \
                gives them back too, since logind's lock ends with its descriptor and the \
                session's with the bus connection. Exit code 0 when at least one lock was held \
                for the time asked, and 1 when neither interface gave one.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "audio play",
        aliases: &[],
        category: Category::Audio,
        summary: "Play a short marked sound into a sink and record each buffer written",
        syntax: "audio play [--node <node>] [--level <dBFS>] [--repeat <count>] \
                 [--interval-ms <ms>] [--lead-ms <ms>] [--tail-ms <ms>] [--latency <frames>] \
                 [--out <file>]",
        args: &[
            (
                "--node <node>",
                "The sink to play into: A node id, as `dsisee audio observe` lists it, or a node \
                 name. Default: The default sink, as the session manager picks it.",
            ),
            (
                "--level <dBFS>",
                "The marker's level in dB relative to full scale, from -90 to 0 (default: -40, \
                 a hundredth of full scale, which is faint at an ordinary volume).",
            ),
            (
                "--repeat <count>",
                "How many markers to play, 1 to 1000 (default: 1). Several give `dsitell audio` \
                 a distribution.",
            ),
            (
                "--interval-ms <ms>",
                "From the start of one marker to the start of the next (default: 1000; at \
                 least 171, which is two markers).",
            ),
            (
                "--lead-ms <ms>",
                "Silence before the first marker, which lets the stream start (default: 500).",
            ),
            (
                "--tail-ms <ms>",
                "Silence after the last marker, which lets it leave the graph before the \
                 stream is closed (default: 500).",
            ),
            (
                "--latency <frames>",
                "The buffer size to ask the graph for, in frames at 48 kHz (16 to 8192), as the \
                 stream's node.latency. Default: Not asked. A small one can change the graph's \
                 own cycle for every stream while this one is connected.",
            ),
            ("--out <file>", "Also write the capture to this file."),
        ],
        examples: &[
            "dsido audio play --out play.json",
            "dsido audio play --repeat 5 --out play.json",
            "dsido audio play --level -60 --repeat 20 --interval-ms 500",
            "dsitell audio play.json stream.json",
        ],
        needs: "A running PipeWire daemon with a session manager, and a sink. A build with the \
                pipewire feature, which links libpipewire and is in `full` and not in \
                `portable`: In any other build the command is there, takes the same arguments, \
                and ends as not available with exit code 1, naming the feature.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
        notes: "Makes a sound, which is why it is here and not in dsisee: An 85 ms hiss for \
                each marker, out of whatever the sink is, at the level given. What it plays is \
                a marker made to be found exactly and not guessed at: A maximum length \
                sequence, the 2047 bits an 11-bit shift register with the feedback polynomial \
                x^11 + x^2 + 1 puts out before it repeats, each bit one chip of +level or \
                -level held for two samples, 4094 samples at 48 kHz. It was chosen over a tone \
                or a chirp for four reasons. It is made with integer arithmetic, so this \
                command and the watcher's detector compute the same samples and neither needs \
                a file. Its correlation with itself has one peak one sample wide, so its \
                place in a stream is one sample and not a range. Its energy is spread over \
                the band, so it is a faint hiss and not a tone, and it is found up to 12 dB \
                below other sound. And holding each chip two samples keeps most of it below a \
                quarter of the sample rate, so a converter in the path does not remove it. \
                The command connects to the session's PipeWire daemon as any player does and \
                makes one playback stream that offers one format, 32-bit float samples at 48 \
                kHz, one channel, which the stream's own converter turns into what the sink \
                runs at. Recorded: What it set out to play (action); the connection, with the \
                format offered as its parameter object, the properties and what it was pointed \
                at; each format every sink enumerates; each change of state; the format \
                settled on; the link the session manager made, which says which sink was \
                played into; and every buffer the graph asked for (buffer_written), with when \
                it was asked for and when it was handed back filled, both on the instrument's \
                clock, how many frames the graph wanted and how many were written, where in \
                the stream its first frame is, the stream's time report (pw_time: now, rate, \
                ticks, delay, queued, buffered and the two buffer counts), and which part of \
                a marker it holds. A marker always begins on the first frame of a buffer, so \
                the time its first sample was handed to the graph is the time that buffer \
                was. Each marker's start is also a record of its own (marker_played) with the \
                frame, the buffer, both of that buffer's times, and the delay the stream \
                reported for itself at that moment. Silence is written before, between and \
                after the markers. The capture holds no sound. `dsitell audio` pairs it with \
                the capture of `dsisee audio stream`, taken on the same sink while this ran, \
                and reports the time from playing to hearing. The health summary of the \
                capture shows the playback route working when the graph took the buffers of \
                every marker, and broken with AUDIO-003 when the stream failed; whether the \
                sound was heard is not something this capture alone can say. The run is the \
                window asked for and does not count against the global --timeout. A run the \
                graph does not ask for all the buffers of, within its own length and five \
                seconds more, ends as failed with what was written until then.",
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
            "A command (\"eis inject\") for its full help, or a group (\"eis\") for that \
             group's commands.",
        )],
        examples: &["dsido help", "dsido help wlr inject"],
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

/// Compact command summary appended to `dsido --help`.
fn after_help() -> String {
    let mut out = String::with_capacity(2048);
    out.push_str("COMMANDS:\n");
    out.push_str("  dsido changes the machine: Its input reaches the live desktop, its\n");
    out.push_str("  animation the screen, its sound the sink it is played into, and its\n");
    out.push_str("  inhibitor what the session does when nobody is at it.\n");
    out.push_str(
        "  Run `dsido help` for full documentation or `dsido help <cmd>` for details.\n\n",
    );

    out.push_str(&help::command_table(COMMANDS));

    out.push_str("ACTIONS (the same on every route):\n");
    out.push_str("  key <name>   text <text>   click [--at x,y]   move --at x,y | --by dx,dy\n");
    out.push_str("  scroll --by dx,dy   touch tap --at x,y   touch drag --at x,y --to x,y\n");
    out.push_str("  (touch: libei and the kernel route; the wlroots route has no touch)\n\n");

    out.push_str("GATES:\n");
    out.push_str("  [dialog]        the desktop asks a person for permission first\n");
    out.push_str("  [privileged]    the command needs more rights than the user has\n");
    out.push_str("  [side effects]  the command changes the machine's state\n\n");

    out.push_str(cli::SESSION_WATCH_HELP);
    out.push_str(cli::MACHINE_STATE_HELP);
    out.push_str(cli::TIME_LIMITS_HELP);
    out.push_str(cli::EXIT_CODES_HELP);

    out.push_str("EXAMPLES:\n");
    out.push_str("  dsido session inhibit --duration 15m --out inhibit.json\n");
    #[cfg(feature = "eis")]
    out.push_str("  dsido eis inject text \"Hello, world\"\n");
    #[cfg(feature = "input")]
    out.push_str("  dsido wlr inject click --at 640,400\n");
    #[cfg(feature = "kernel")]
    out.push_str("  dsido kernel inject key enter --elevate-with sudo\n");
    #[cfg(feature = "input")]
    out.push_str("  dsido screen animate --rate 60 --out animate.json\n");
    out.push_str("  dsido audio play --repeat 5 --out play.json\n");
    out.push_str("  dsido help\n");

    out
}

/// Full help listing for `dsido help`.
fn full_help() -> String {
    let mut out = String::with_capacity(2048);
    out.push_str("dsido - drive a Linux desktop by injecting input\n\n");
    out.push_str(
        "Usage: dsido [--json] [--verbose] [--timeout <s>] [--junit <file>] [--out <file>] \
         <command>\n",
    );
    out.push_str("Run `dsido --help` for global flags. Run `dsido help <cmd>` for details.\n");
    out.push_str("─────────────────────────────────────────────────────────────────────\n\n");

    out.push_str(&help::command_listing(COMMANDS));

    out.push_str(
        "Every driving command changes the machine: Its input reaches the live desktop, the \
         frames of `screen animate` the screen, the sound of `audio play` the sink it is \
         played into, and the locks of `session inhibit` what the session does when nobody \
         is at it.\n",
    );
    out.push_str(
        "Every input route takes the same actions, which are key, text, click, move, scroll \
         and touch (one finger: tap or drag; not on the wlroots route, which has no touch \
         protocol). Each command writes a capture of what it sent.\n",
    );
    out.push_str(cli::SESSION_WATCH_LINE);
    out.push_str(cli::MACHINE_STATE_LINE);
    out.push_str("[dialog] marks a command that needs a person to approve a permission dialog.\n");
    out.push_str("[privileged] marks a command that needs more rights than the user has.\n");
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
    // Every driving command writes a capture of what it did, also when the
    // limit runs out or a signal arrives, so each holds itself to the limit.
    let limited_by = if matches!(cli.command, Command::Help { .. }) {
        cli::LimitedBy::Runner
    } else {
        cli::LimitedBy::Command
    };
    cli::exit_with_outcome(BIN, &cli.flags, &bounds, case_name, limited_by, command).await;
}

/// The action a command line names, as the steps to send. An action that is
/// not well formed is a usage error, which ends the program as one.
#[cfg(any(feature = "eis", feature = "kernel"))]
fn injection_of(args: &crate::drive::vocabulary::ActionArgs) -> crate::drive::injection::Injection {
    injection_on_layout(args, None)
}

/// The same, with a text typed on the layout a command line names. A layout
/// no table was generated for is a usage error too.
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
fn injection_on_layout(
    args: &crate::drive::vocabulary::ActionArgs,
    layout: Option<&str>,
) -> crate::drive::injection::Injection {
    use crate::drive::vocabulary;

    let made = vocabulary::parse(args).and_then(|(action, extent)| {
        let table = layout.map(vocabulary::layout_named).transpose()?;
        Ok(crate::drive::injection::Injection::on_layout(
            action, extent, table,
        ))
    });
    match made {
        Ok(injection) => injection,
        Err(why) => {
            clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
        }
    }
}

/// The wait for a witness window a command line asks for, with the route
/// whose capture the wait is recorded in.
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
fn wait_for(
    route: crate::drive::injection::Route,
    args: &crate::drive::vocabulary::ActionArgs,
) -> Option<(crate::drive::injection::Route, std::time::Duration)> {
    args.wait_witness.map(|limit| (route, limit))
}

/// The wait for a witness's seat to have touch a command line asks for:
/// With `--wait-witness`, for as long as that wait at most.
#[cfg(any(feature = "eis", feature = "kernel"))]
fn touch_wait_for(
    args: &crate::drive::vocabulary::ActionArgs,
    bounds: &Bounds,
) -> Option<crate::drive::injection::WitnessTouch> {
    args.wait_witness
        .map(|limit| crate::drive::injection::WitnessTouch {
            limit,
            window: std::sync::Arc::clone(&bounds.window),
        })
}

/// The action an injection capture recorded, to be sent again. A file that
/// is not a capture, or a capture that holds no single action, is a usage
/// error, which ends the program as one before anything is opened.
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
fn replayed_injection(path: &std::path::Path) -> crate::drive::injection::Injection {
    let recorded = crate::capture::read(path)
        .map_err(|fault| fault.to_string())
        .and_then(|capture| {
            crate::drive::replay::recorded(&capture)
                .map_err(|why| format!("{}: {why}", path.display()))
        });
    match recorded {
        Ok(injection) => injection,
        Err(why) => {
            clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
        }
    }
}

/// The `eis` commands: Inject and replay through libei.
#[cfg(feature = "eis")]
async fn dispatch_eis(
    action: &EisAction,
    json: bool,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    match action {
        EisAction::Inject(args) => {
            let injection = injection_of(&args.action);
            let dialog = args.dialog.wait(&bounds.person, json);
            let persistence = args.persist.persistence_or_exit();
            let ready = touch_wait_for(&args.action, bounds).map_or_else(
                || args.settle.ready(),
                crate::drive::eis_inject::TouchReady::Witness,
            );
            let mut injector =
                crate::drive::eis_inject::injector(injection.clone(), (dialog, persistence), ready);
            let wait = wait_for(crate::drive::injection::EIS, &args.action);
            crate::drive::injection::run(injector.as_mut(), &injection, wait, sink, bounds).await
        }
        EisAction::Replay(args) => {
            let injection = replayed_injection(&args.capture);
            let dialog = args.dialog.wait(&bounds.person, json);
            let persistence = args.persist.persistence_or_exit();
            let mut injector = crate::drive::eis_inject::injector(
                injection.clone(),
                (dialog, persistence),
                args.settle.ready(),
            );
            crate::drive::injection::run(injector.as_mut(), &injection, None, sink, bounds).await
        }
    }
}

async fn dispatch(cli: &Cli, bounds: &Bounds) -> Result<()> {
    let sink = &CaptureSink {
        json: cli.flags.json,
        out: cli.out.clone(),
        shareable: false,
    };
    match &cli.command {
        #[cfg(feature = "eis")]
        Command::Eis { action } => dispatch_eis(action, cli.flags.json, sink, bounds).await,
        #[cfg(feature = "input")]
        Command::Wlr { action } => match action {
            WlrAction::Inject(args) => {
                let injection = injection_on_layout(&args.action, args.layout.as_deref());
                let mut injector = crate::drive::wlr_inject::injector(injection.clone());
                let wait = wait_for(crate::drive::injection::WLR, &args.action);
                crate::drive::injection::run(injector.as_mut(), &injection, wait, sink, bounds)
                    .await
            }
            WlrAction::Replay(args) => {
                let injection = replayed_injection(&args.capture);
                let mut injector = crate::drive::wlr_inject::injector(injection.clone());
                crate::drive::injection::run(injector.as_mut(), &injection, None, sink, bounds)
                    .await
            }
        },
        #[cfg(feature = "kernel")]
        Command::Kernel { action } => match action {
            KernelAction::Inject(args) => {
                let injection = injection_of(&args.action);
                let mut injector = crate::drive::kernel_inject::injector(
                    injection.clone(),
                    (&args.start).into(),
                    touch_wait_for(&args.action, bounds),
                );
                let wait = wait_for(crate::drive::injection::KERNEL, &args.action);
                crate::drive::injection::run(injector.as_mut(), &injection, wait, sink, bounds)
                    .await
            }
            KernelAction::Replay(args) => {
                let injection = replayed_injection(&args.capture);
                let mut injector = crate::drive::kernel_inject::injector(
                    injection.clone(),
                    (&args.start).into(),
                    None,
                );
                crate::drive::injection::run(injector.as_mut(), &injection, None, sink, bounds)
                    .await
            }
        },
        #[cfg(feature = "eis")]
        Command::InputCapture { action } => match action {
            InputCaptureAction::Enable(args) => {
                crate::dissect::input::input_capture::run(BIN, args, true, sink, bounds).await
            }
        },
        #[cfg(feature = "clipboard")]
        Command::Clipboard { action } => match action {
            ClipboardAction::Set(args) => {
                crate::drive::clipboard_set::run(args, sink, bounds).await
            }
        },
        #[cfg(feature = "outputs")]
        Command::Output { action } => match action {
            OutputAction::Set(args) => crate::drive::output_set::run(args, sink, bounds).await,
        },
        #[cfg(feature = "input")]
        Command::Screen { action } => match action {
            ScreenAction::Animate(args) => {
                crate::drive::screen_animate::run(args, sink, bounds).await
            }
        },
        Command::Audio { action } => match action {
            AudioAction::Play(args) => crate::drive::audio_play::run(args, sink, bounds).await,
        },
        Command::Load { action } => match action {
            LoadAction::Cpu(args) => crate::drive::load::run_cpu(args, sink, bounds).await,
            LoadAction::Memory(args) => crate::drive::load::run_memory(args, sink, bounds).await,
        },
        Command::Session { action } => match action {
            SessionAction::Inhibit(args) => {
                crate::drive::session_inhibit::run(args, sink, bounds).await
            }
        },
        Command::Help { command } => help::print_help(&help_pages(), command),
    }
}

/// The test case name written to a `JUnit` report for this command.
fn junit_case_name(command: &Command) -> &'static str {
    match command {
        #[cfg(feature = "eis")]
        Command::Eis { action } => match action {
            EisAction::Inject(_) => "eis-inject",
            EisAction::Replay(_) => "eis-replay",
        },
        #[cfg(feature = "input")]
        Command::Wlr { action } => match action {
            WlrAction::Inject(_) => "wlr-inject",
            WlrAction::Replay(_) => "wlr-replay",
        },
        #[cfg(feature = "kernel")]
        Command::Kernel { action } => match action {
            KernelAction::Inject(_) => "kernel-inject",
            KernelAction::Replay(_) => "kernel-replay",
        },
        #[cfg(feature = "eis")]
        Command::InputCapture { action } => match action {
            InputCaptureAction::Enable(_) => "input-capture-enable",
        },
        #[cfg(feature = "clipboard")]
        Command::Clipboard { action } => match action {
            ClipboardAction::Set(_) => "clipboard-set",
        },
        #[cfg(feature = "outputs")]
        Command::Output { action } => match action {
            OutputAction::Set(_) => "output-set",
        },
        #[cfg(feature = "input")]
        Command::Screen { action } => match action {
            ScreenAction::Animate(_) => "screen-animate",
        },
        Command::Audio { action } => match action {
            AudioAction::Play(_) => "audio-play",
        },
        Command::Load { action } => match action {
            LoadAction::Cpu(_) => "load-cpu",
            LoadAction::Memory(_) => "load-memory",
        },
        Command::Session { action } => match action {
            SessionAction::Inhibit(_) => "session-inhibit",
        },
        Command::Help { .. } => "help",
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;
    use crate::help_core::HelpCategory as _;

    #[test]
    fn every_command_is_in_a_category_the_listings_show() {
        for doc in COMMANDS {
            assert!(Category::ORDER.contains(&doc.category), "{}", doc.name);
        }
    }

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
    fn every_driving_command_declares_its_side_effects() {
        for doc in COMMANDS.iter().filter(|d| d.category != Category::Info) {
            assert!(doc.side_effects, "{}", doc.name);
            assert!(help::command_help(BIN, COMMANDS, doc.name).is_some());
        }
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
        crate::manual::assert_as_stored("dsido", &Cli::command());
    }

    #[test]
    fn the_command_line_parses() {
        Cli::command().debug_assert();
        assert!(Cli::try_parse_from(["dsido", "help"]).is_ok());
        assert!(Cli::try_parse_from(["dsido", "portal", "diagnose"]).is_err());
    }

    #[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
    #[test]
    fn every_route_takes_the_same_action_words_and_documents_them_alike() {
        let routes: Vec<&CommandDoc> = COMMANDS
            .iter()
            .filter(|doc| doc.name.ends_with(" inject"))
            .collect();
        assert!(!routes.is_empty());
        for doc in &routes {
            let group = doc.name.trim_end_matches(" inject");
            for line in [
                vec!["key", "enter"],
                vec!["text", "hi"],
                vec!["click", "--at", "1,2"],
                vec!["move", "--by", "-3,4"],
                vec!["scroll", "--by", "0,1"],
                vec!["touch", "tap", "--at", "1,2"],
                vec![
                    "touch", "drag", "--at", "1,2", "--to", "3,4", "--steps", "5",
                ],
            ] {
                let mut full = vec!["dsido", group, "inject"];
                full.extend(line);
                assert!(Cli::try_parse_from(&full).is_ok(), "{full:?}");
            }
            // A gesture is a value of `touch`, and no action of its own.
            assert!(Cli::try_parse_from(["dsido", group, "inject", "drag"]).is_err());
            // The first eight arguments are the shared ones, word for word.
            assert_eq!(doc.args[..8], routes[0].args[..8], "{}", doc.name);
            assert!(
                doc.syntax.contains(
                    "<key|text|click|move|scroll|touch> [value] [--at <x,y>] [--to <x,y>]"
                )
            );
            assert!(doc.notes.contains("from one table every route shares"));
            // Every route says what each route has for touch.
            assert!(doc.notes.contains("touch is one finger on a touchscreen"));
            assert!(
                doc.notes
                    .contains("The route's two protocols create a virtual keyboard")
            );
            assert!(doc.notes.contains("dsido-uinput-v2"));
        }
    }

    #[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
    #[test]
    fn every_route_replays_a_capture_and_says_what_a_replay_is() {
        let routes: Vec<&CommandDoc> = COMMANDS
            .iter()
            .filter(|doc| doc.name.ends_with(" replay"))
            .collect();
        // Each route that injects also replays.
        assert_eq!(
            routes.len(),
            COMMANDS
                .iter()
                .filter(|doc| doc.name.ends_with(" inject"))
                .count()
        );
        for doc in routes {
            let group = doc.name.trim_end_matches(" replay");
            assert!(Cli::try_parse_from(["dsido", group, "replay", "inject.json"]).is_ok());
            // A replay takes its action from the capture and from nowhere else.
            assert!(Cli::try_parse_from(["dsido", group, "replay"]).is_err());
            assert!(
                Cli::try_parse_from(["dsido", group, "replay", "inject.json", "key", "a"]).is_err()
            );
            assert!(doc.notes.contains("What is replayed is the stimulus"));
            // It has the gates of the route's inject.
            let inject = COMMANDS
                .iter()
                .find(|other| other.name == format!("{group} inject"))
                .unwrap();
            assert_eq!(
                (doc.permission_dialog, doc.needs_privilege, doc.side_effects),
                (
                    inject.permission_dialog,
                    inject.needs_privilege,
                    inject.side_effects
                ),
                "{}",
                doc.name
            );
        }
    }

    #[cfg(feature = "input")]
    #[test]
    fn the_screen_is_animated_at_a_rate_with_a_pattern() {
        for line in [
            vec!["dsido", "screen", "animate"],
            vec![
                "dsido",
                "screen",
                "animate",
                "--rate",
                "30",
                "--duration",
                "5",
            ],
            vec![
                "dsido",
                "screen",
                "animate",
                "--pattern",
                "flash",
                "--fullscreen",
            ],
            vec!["dsido", "screen", "animate", "--pattern", "marker"],
        ] {
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
        }
        assert!(Cli::try_parse_from(["dsido", "screen", "animate", "--pattern", "noise"]).is_err());
        assert!(Cli::try_parse_from(["dsido", "screen", "animate", "--rate", "fast"]).is_err());
        // Watching the screen is dsisee's.
        assert!(Cli::try_parse_from(["dsido", "screen", "observe"]).is_err());
        assert!(Cli::try_parse_from(["dsido", "screen", "animate", "--read-markers"]).is_err());
        let doc = COMMANDS
            .iter()
            .find(|doc| doc.name == "screen animate")
            .unwrap();
        assert!(doc.side_effects && !doc.permission_dialog && !doc.needs_privilege);
        // The help states the marker's encoding, its cell size and its check.
        for said in ["9 by 9 cells", "24 pixels", "CRC-8", "modulo 65536"] {
            assert!(doc.notes.contains(said), "{said}");
        }
    }

    #[test]
    fn a_marker_is_played_in_every_build_with_a_level_below_zero() {
        for line in [
            vec!["dsido", "audio", "play"],
            vec!["dsido", "audio", "play", "--level", "-60", "--repeat", "5"],
            vec![
                "dsido",
                "audio",
                "play",
                "--node",
                "57",
                "--interval-ms",
                "500",
                "--lead-ms",
                "200",
                "--tail-ms",
                "200",
                "--latency",
                "256",
            ],
        ] {
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
        }
        // Listening is dsisee's.
        assert!(Cli::try_parse_from(["dsido", "audio", "stream"]).is_err());
        assert!(Cli::try_parse_from(["dsido", "audio", "observe"]).is_err());
        assert!(Cli::try_parse_from(["dsido", "audio", "play", "--expect", "5"]).is_err());
    }

    #[cfg(feature = "clipboard")]
    #[test]
    fn the_clipboard_is_set_with_marked_content_or_a_text() {
        for line in [
            vec!["dsido", "clipboard", "set"],
            vec!["dsido", "clipboard", "set", "Hello, world", "--hold", "30"],
            vec![
                "dsido",
                "clipboard",
                "set",
                "--primary",
                "--size",
                "1048576",
            ],
            vec![
                "dsido",
                "clipboard",
                "set",
                "--route",
                "wlr-data-control",
                "--mime",
                "text/plain",
            ],
            vec![
                "dsido",
                "clipboard",
                "set",
                "--route",
                "portal",
                "--allow-dialogs",
            ],
        ] {
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
        }
        // Reading the clipboard is dsisee's.
        assert!(Cli::try_parse_from(["dsido", "clipboard", "observe"]).is_err());
        assert!(Cli::try_parse_from(["dsido", "clipboard", "set", "--read"]).is_err());
    }

    #[cfg(feature = "outputs")]
    #[test]
    fn an_output_is_changed_by_mode_scale_or_transform() {
        for line in [
            vec!["dsido", "output", "set", "--scale", "1.5", "--test-only"],
            vec![
                "dsido",
                "output",
                "set",
                "--output",
                "DP-1",
                "--mode",
                "1920x1080@60",
            ],
            vec!["dsido", "output", "set", "--transform", "90", "--hold", "2"],
        ] {
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
        }
        for route in ["auto", "wlr", "mutter", "kde"] {
            assert!(
                Cli::try_parse_from(["dsido", "output", "set", "--scale", "2", "--route", route])
                    .is_ok(),
                "{route}"
            );
        }
        assert!(
            Cli::try_parse_from([
                "dsido",
                "output",
                "set",
                "--route",
                "mutter",
                "--mode",
                "1920x1080",
                "--persistent",
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "dsido", "output", "set", "--scale", "2", "--route", "kscreen"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["dsido", "output", "observe"]).is_err());
        assert!(Cli::try_parse_from(["dsido", "output", "set", "--scale", "big"]).is_err());
    }

    #[cfg(feature = "kernel")]
    #[test]
    fn the_kernel_route_is_the_one_that_declares_privilege() {
        for doc in COMMANDS {
            assert_eq!(
                doc.needs_privilege,
                doc.name.starts_with("kernel "),
                "{}",
                doc.name
            );
        }
        let parsed = Cli::try_parse_from([
            "dsido",
            "kernel",
            "inject",
            "key",
            "a",
            "--elevate-with",
            "sudo",
            "--settle-ms",
            "800",
            "--settle-after-ms",
            "400",
        ]);
        assert!(parsed.is_ok());
    }
}
