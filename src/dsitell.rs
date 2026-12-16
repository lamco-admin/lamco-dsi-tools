//! dsitell application: the analyzing tool.
//!
//! dsitell reads captures and never touches the live system. Every command
//! takes capture files (or standard input) that `dsisee` wrote, and says
//! something about them: the health summary with its findings, the timing
//! report, the redacted bundle. It reaches no bus, no compositor and no
//! `PipeWire`; a test at the foot of this file holds it to that.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Parser, Subcommand};
use serde::Serialize;

use crate::bundle::{self, RedactionReport};
use crate::capture::{self, Capture, OutcomeStatus, ReadFault};
use crate::capture_stream;
use crate::fingerprint;
use crate::help::{self, Category, CommandDoc, HelpPages};
use crate::lens::audio_loop;
use crate::lens::clipboard;
use crate::lens::closed_loop;
use crate::lens::compare::{self, Comparison, RegressionClass, TimingPolicy};
use crate::lens::findings::{self, FindingKind};
use crate::lens::glass;
use crate::lens::health::{self, HealthSummary, State};
use crate::lens::injection;
use crate::lens::matrix;
use crate::lens::replay;
use crate::lens::session_state;
use crate::lens::soak;
use crate::lens::timing_report::{self, ClockMismatch, TimingReport};
use crate::report::{self, JunitReport};

const BIN: &str = "dsitell";

/// Read captures written by dsisee and dsido: health, findings, timing, comparison, replay, and redacted copies.
#[derive(Parser)]
#[command(
    name = "dsitell",
    version,
    disable_help_subcommand = true,
    after_help = crate::dsitell::after_help()
)]
struct Cli {
    /// Output JSON instead of human-readable text
    #[arg(global = true, long)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "The health summary of a capture, by function, with findings")]
    Health(HealthArgs),
    #[command(about = "Every duration a capture supports, in one form")]
    Timing(TimingArgs),
    #[command(about = "Pair an injection capture with a witness capture: The closed loop")]
    Loop(LoopArgs),
    #[command(
        about = "Pair marked frames with the captured buffers that show them: Input to pixels"
    )]
    Glass(GlassArgs),
    #[command(about = "Pair a clipboard set capture with a watcher's: The clipboard loop")]
    Clipboard(ClipboardArgs),
    #[command(about = "Pair an audio play capture with a monitor stream's: The audio loop")]
    Audio(AudioArgs),
    #[command(about = "Compare two captures: A baseline and a candidate")]
    Compare(CompareArgs),
    #[command(about = "Set several captures side by side, one column each")]
    Matrix(MatrixArgs),
    #[command(about = "Read a capture again with this build's lenses")]
    Replay(ReplayArgs),
    #[command(about = "Write a redacted copy of a capture, with its health summary")]
    Bundle(BundleArgs),
    #[command(about = "Write a redacted copy of a directory of captures, with a manifest")]
    Scrub(ScrubArgs),
    #[command(about = "List the catalog of findings, or explain one")]
    Findings(FindingsArgs),
    #[command(about = "Show command help: all commands or one command")]
    Help {
        /// A command ("health")
        command: Vec<String>,
    },
}

#[derive(clap::Args)]
struct HealthArgs {
    /// Capture files written by dsisee ("-" or none for standard input)
    captures: Vec<PathBuf>,

    #[arg(
        long,
        help = "Also exit 1, and fail the JUnit case, for a function that is absent"
    )]
    fail_on_absent: bool,

    #[arg(
        long,
        value_name = "FILE",
        help = "Write a JUnit XML report with one test case per function"
    )]
    junit: Option<PathBuf>,

    /// The capture of the `dsido screen animate` that ran beside these captures: The findings of the run then count only the lengths inside the time it was presenting
    #[arg(long, value_name = "CAPTURE")]
    animation: Option<PathBuf>,
}

#[derive(clap::Args)]
struct TimingArgs {
    /// Capture files written by dsisee ("-" or none for standard input)
    captures: Vec<PathBuf>,

    /// Follow one figure over time: Its distribution over the whole capture, the lengths over each threshold, the longest ones with when they happened, and a row for each bucket of time. Takes one capture
    #[arg(long, value_name = "FIGURE")]
    series: Option<String>,

    /// With --series: The length of a bucket (as 10s, 1m or 500ms)
    #[arg(long, value_name = "DURATION", default_value = "10s", value_parser = crate::timing::parse_span)]
    bucket: std::time::Duration,

    /// With --series: Count the lengths longer than this (as 50ms); may be given several times. Without it the threshold is ten times the median
    #[arg(long, value_name = "DURATION", value_parser = crate::timing::parse_span)]
    over: Vec<std::time::Duration>,

    /// With --series: Print the report as Markdown
    #[arg(long)]
    markdown: bool,

    /// With --series: Count only the lengths that began this long after the start of the capture or later (as 5s or 2m)
    #[arg(long, value_name = "OFFSET", value_parser = crate::timing::parse_span)]
    from: Option<std::time::Duration>,

    /// With --series: Count only the lengths that ended this long after the start of the capture or earlier (as 570s or 9m)
    #[arg(long, value_name = "OFFSET", value_parser = crate::timing::parse_span)]
    until: Option<std::time::Duration>,

    /// With --series: The capture of the `dsido screen animate` that ran beside this capture; only the lengths inside the time it was presenting are counted
    #[arg(long, value_name = "CAPTURE")]
    animation: Option<PathBuf>,

    /// With --series: Leave out the lengths that reached into a time in which the capture's own watch says the session was locked, idle, not active or had an output switched off
    #[arg(long)]
    exclude_locked: bool,
}

#[derive(clap::Args)]
struct LoopArgs {
    /// The capture a `dsido ... inject --out` wrote
    injection: PathBuf,

    /// The capture `dsisee input witness --out` wrote
    witness: PathBuf,
}

#[derive(clap::Args)]
struct GlassArgs {
    /// Two captures (`dsido screen animate`, then a capture taken with --read-markers) or three (`dsido <route> inject`, `dsisee input witness --markers`, then the capture)
    #[arg(required = true, num_args = 2..=3, value_name = "CAPTURE")]
    captures: Vec<PathBuf>,
}

#[derive(clap::Args)]
struct ClipboardArgs {
    /// The capture `dsido clipboard set --out` wrote
    set: PathBuf,

    /// The capture `dsisee clipboard observe --read --out` wrote
    watch: PathBuf,
}

#[derive(clap::Args)]
struct AudioArgs {
    /// The capture `dsido audio play --out` wrote
    play: PathBuf,

    /// The capture `dsisee audio stream --out` wrote
    stream: PathBuf,
}

#[derive(clap::Args)]
struct BundleArgs {
    /// The capture file to redact ("-" for standard input)
    capture: PathBuf,

    /// The file the bundle is written to
    #[arg(long, value_name = "FILE")]
    out: PathBuf,

    /// Also replace the application identifiers of the windows a capture taken with --window lists
    #[arg(long)]
    redact_app_ids: bool,
}

/// The word that asks for every class of regression.
const EVERY_CLASS: &str = "all";

#[derive(clap::Args)]
struct CompareArgs {
    /// The capture the other is measured against
    baseline: PathBuf,

    /// The capture that is compared with the baseline
    candidate: PathBuf,

    /// Exit 1 on a regression of these classes: findings, health, coverage, interfaces, timing, all
    #[arg(
        long,
        value_name = "CLASS",
        value_delimiter = ',',
        value_parser = ["findings", "health", "coverage", "interfaces", "timing", EVERY_CLASS]
    )]
    fail_on: Vec<String>,

    /// How many percent longer a median has to be to count as a timing regression
    #[arg(long, value_name = "PERCENT", default_value_t = 25.0)]
    timing_threshold: f64,

    /// How many values both medians have to rest on to count as a timing regression
    #[arg(long, value_name = "COUNT", default_value_t = 5)]
    timing_min_count: usize,

    #[arg(
        long,
        value_name = "FILE",
        help = "Write a JUnit XML report with one test case per class of regression"
    )]
    junit: Option<PathBuf>,
}

#[derive(clap::Args)]
struct MatrixArgs {
    /// Capture files, one column each, in this order
    #[arg(required = true)]
    captures: Vec<PathBuf>,

    /// Print Markdown tables in place of text
    #[arg(long)]
    markdown: bool,

    /// Also list the figures about the instrument's own run
    #[arg(long)]
    all_timings: bool,
}

#[derive(clap::Args)]
struct ReplayArgs {
    /// Capture files ("-" or none for standard input)
    captures: Vec<PathBuf>,

    /// Write the capture with this build's reading beside its records (one capture only)
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
}

#[derive(clap::Args)]
struct ScrubArgs {
    /// The directory that holds the captures
    directory: PathBuf,

    /// The directory the redacted copies and the manifest are written to
    #[arg(long, value_name = "DIRECTORY")]
    out: PathBuf,

    /// Also replace the application identifiers of the windows a capture taken with --window lists
    #[arg(long)]
    redact_app_ids: bool,
}

#[derive(clap::Args)]
struct FindingsArgs {
    /// A finding identifier, for example PORTAL-001
    id: Option<String>,

    /// Print the catalog as the reference document
    #[arg(long)]
    markdown: bool,
}

/// dsitell's command registry, rendered through the shared `help` formatters.
static COMMANDS: &[CommandDoc] = &[
    CommandDoc {
        name: "health",
        aliases: &[],
        category: Category::Health,
        summary: "The health summary of a capture, by function, with findings",
        syntax: "health [--fail-on-absent] [--junit <file>] [--animation <capture>] [<capture>...]",
        args: &[
            (
                "[<capture>...]",
                "Capture files written by dsisee. With none, or with \"-\", the capture is read \
                 from standard input, which has to be a pipe or a file and not a terminal. Each \
                 capture gets its own summary.",
            ),
            (
                "--fail-on-absent",
                "Count a function that is absent as failing: exit 1, and a failed JUnit case. \
                 Without it only a broken function fails.",
            ),
            (
                "--junit <file>",
                "Write a JUnit XML report with one test case per function.",
            ),
            (
                "--animation <capture>",
                "The capture of the `dsido screen animate` that ran beside these captures. The findings of the run then count only the lengths inside the time it was presenting. It has to name the machine and boot of each capture.",
            ),
        ],
        examples: &[
            "dsisee observe --out capture.json && dsitell health capture.json",
            "dsisee --json observe | dsitell health",
            "dsitell --json health capture.json",
            "dsitell health --fail-on-absent --junit health.xml capture.json",
            "dsitell health capture.jsonl --animation animate.jsonl",
        ],
        needs: "A capture file. No session, no bus and no compositor: it reads the file and \
                nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Reads a capture and reports eight functions in this order: session, compositor \
                and protocols, portal, capture, input, clipboard, audio, outputs. Each gets one \
                of seven states. working: an observation shows it working. present: the pieces are \
                there and nothing exercised them. absent: it was looked for and is not there. \
                broken: an observation shows a failure. not examined: no dissector looked, with \
                the reason (not available, skipped behind a gate, refused, failed, timed out, or \
                not in the capture). tried and failed: the route was tried and the instrument could not \
                carry the attempt through (a buffer it had to make was not made), with the \
                reason; it is not a finding against the desktop. absent is a claim about the desktop and needs evidence that \
                the thing is not there, so a service that is not running and that D-Bus can \
                start on demand is not examined, with the reason: The portal whose name has no \
                owner and is listed as activatable, and every route through it. Only a name \
                that is neither owned nor activatable, or one still unowned after dsisee asked \
                for a start, makes the portal and its routes absent. assumed: the only basis is the built-in table, which is \
                said, with the table's stated basis. Every statement names the indexes of the \
                records it rests on, counted from zero in the capture's records list, or the \
                dissector whose outcome it reports. Capture has three routes: \
                ext-image-copy-capture-v1, the ScreenCast portal with PipeWire, and \
                wlr-screencopy. Input has four: libei through the RemoteDesktop portal, the \
                wlroots virtual keyboard and pointer protocols, the kernel's uinput, and the \
                InputCapture portal, which is input toward a program. Clipboard has three: \
                ext-data-control-v1, wlr-data-control, and the portal's Clipboard interface on \
                a RemoteDesktop session. Audio has two, PipeWire sinks and PipeWire sources, \
                both read from the records of the PipeWire graph; the playback route is also \
                decided by the records of a stream on a sink's monitor and of the stream that \
                plays the marker, where a capture holds them. Outputs has six: \
                wl_output with xdg-output, KWin's kde_output_device_v2, \
                wlr-output-management, Mutter's DisplayConfig, the KScreen backend, and \
                KWin's kde_output_management_v2, which only changes outputs: It is listed \
                from the registry, and what `dsido output set` did through it decides its \
                state in a capture that command wrote. The same goes for the drivers of \
                wlr-output-management and of Mutter's DisplayConfig, each read under the \
                route of its interface. On a \
                KWin session where the KScreen service is not there, that is said as how KWin \
                is built and is no finding. A function with routes is \
                broken when a route was exercised and failed; otherwise its best route decides, \
                so a route a desktop does not have is no fault while another is there, and it \
                is absent only when every route was looked at and none is there. For input \
                the libei and wlroots routes decide, and the kernel route or the InputCapture \
                route only when one of them was exercised: The uinput node is on nearly every \
                machine and needs rights a session's user lacks, so its being there says \
                nothing about whether a program can drive the desktop. A route is working \
                only where the capture holds an observation of it, and the statements under \
                the route say which. The \
                overall line is the worst state among the functions that were examined; what \
                was not examined and what is assumed are counted beside it and never folded \
                in. One line follows the functions, under \"Also looked for\": Whether the \
                capture shows the draft remote desktop server interface \
                org.freedesktop.RemoteDesktop1 exported, as present, absent or not examined. It \
                is neither a function nor a route: It decides no state, enters no overall \
                state, raises no finding and is no JUnit case. Findings follow, each with a stable identifier, a severity, the records it \
                rests on and what to do; `dsitell findings` lists them all. The exit code is 0 \
                when no examined function is broken, 1 when one is (or is absent, with \
                --fail-on-absent), and 2 when a file is not a capture or has a schema version \
                this build does not know. In the JUnit report working and present pass, broken \
                fails, absent passes unless --fail-on-absent is given, and not examined and \
                assumed are skipped, never passed. With --json the output is one document with \
                a summary per capture. With --animation the two findings of the run that count lengths, SOAK-001 and SOAK-002, count only the lengths that began and ended inside the time the animation of that capture was presenting, which is from the first of its commits to the last, each as the instrument stamped it. A capture that outlasts the animation beside it records the still screen, a frame a second or none, and those lengths are stalls of nothing. A length that reaches across either end is left out too, so the capture interval that ends just after the last commit is not counted. The summary says that it counted so, each such finding says how many lengths were left out on each side, and the JSON document has the span as run_counted_within. Nothing else in the summary reads the animation's capture. An animation capture of another machine or boot exits 2, and so does one that holds no commit of an animation. A capture that holds a watch of the display session (session-state records, which every command that records for a window writes) has what the watch says in the summary: Which session was followed and how it was found (the display session, by the compositor's process, the user's Display session or a graphical session on a seat; or the session of the instrument's own process, which a capture of a build from before 2026-11-28 holds and which is the display session only when the command was started inside it), the instrument's own session where it was another, each span in which it was locked, idle, not active or had an output switched off, with offsets from the start of the capture, the idle inhibitors the capture's command held and those other commands were holding. Such a span raises SOAK-005, and a span that began while an inhibitor was held raises SOAK-006. SOAK-001 then says how many of its stalls reached into a span, SOAK-002 whether the session was so in the part of the run the rate fell in, CAP-007 how many of its steps over missing counters lie in one, and the statement of the marker reading how many buffers with no marker were read in one. None of it decides a function's state. A capture with no watch says nothing of the session, and is not read as one that stayed unlocked. The JSON document has it as session_during_run.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "timing",
        aliases: &[],
        category: Category::Timing,
        summary: "Every duration a capture supports, in one form",
        syntax: "timing [<capture>...] [--series <figure> [--bucket <duration>] [--over \
                 <duration>]... [--from <offset>] [--until <offset>] [--animation <capture>] [--exclude-locked] \
                 [--markdown]]",
        args: &[
            (
                "[<capture>...]",
                "Capture files written by dsisee. With none, or with \"-\", the capture is read \
                 from standard input. Several captures are pooled into one report when they \
                 name the same machine and boot.",
            ),
            (
                "--series <figure>",
                "Follow one figure through one capture over time, in the place of the report \
                 of every figure. The figures are ext_image_copy.ready_interval, \
                 ext_image_copy.request_to_ready, wlr_screencopy.ready_interval, \
                 wlr_screencopy.request_to_ready, portal_screencast.buffer_interval, \
                 animation.commit_interval, animation.deadline_to_commit, \
                 animation.presented_interval and animation.frame_callback_interval.",
            ),
            (
                "--bucket <duration>",
                "With --series: The length of a bucket of time, as 500ms, 10s or 1m (default: \
                 10s).",
            ),
            (
                "--over <duration>",
                "With --series: Count the lengths longer than this, as 50ms. May be given \
                 several times. Without it the one threshold is ten times the median.",
            ),
            (
                "--markdown",
                "With --series: Print the report as Markdown. --json prints it as JSON.",
            ),
            (
                "--from <offset>",
                "With --series: Count only the lengths that began this long after the start of the capture or later, as 5s or 2m.",
            ),
            (
                "--until <offset>",
                "With --series: Count only the lengths that ended this long after the start of the capture or earlier.",
            ),
            (
                "--animation <capture>",
                "With --series: The capture of the `dsido screen animate` that ran beside this capture. Only the lengths inside the time it was presenting are counted. It has to name the capture's machine and boot.",
            ),
        ],
        examples: &[
            "dsitell timing capture.json",
            "dsitell --json timing capture.json",
            "dsitell timing morning.json afternoon.json",
            "dsitell timing move.json cursor.json",
            "dsitell timing soak.jsonl --series wlr_screencopy.ready_interval --bucket 1m",
            "dsitell timing soak.jsonl --series wlr_screencopy.ready_interval --over 50ms --over 1s --markdown",
            "dsitell timing capture.jsonl --series wlr_screencopy.ready_interval --animation animate.jsonl",
            "dsitell timing capture.jsonl --series wlr_screencopy.ready_interval --from 5s --until 9m",
            "dsitell timing cast.jsonl --series portal_screencast.buffer_interval --exclude-locked",
        ],
        needs: "A capture file. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Every line has the same form: name, count, minimum, median, 95th and 99th \
                percentile, maximum, jitter (the standard deviation), the clock the stamps were \
                read from, and whether the figure is measured or estimated. A single length is a \
                line with a count of 1. The lines, each present when the capture has the records \
                for it: capture.window, the whole capture from the instrument starting to \
                observe until it stopped; instrument.process_cpu, the CPU time the instrument's \
                own process had used when the capture closed, on its own clock; \
                dissector.<name>, how long each dissector took; portal.frontend_activation, how \
                long D-Bus took to start the portal when dsisee was told to wake it; \
                eis.open.<step>, each step of \
                opening the libei connection, with the step that waited for a person marked as \
                time spent waiting for a person, and eis.open.working_total, the other steps \
                added up; ext_image_copy.request_to_ready and ext_image_copy.ready_interval on \
                the instrument's clock, and ext_image_copy.presentation_interval on the \
                compositor's, which leaves out and counts a time later than the arrival of the \
                record that carried it, since a time on the monotonic clock the protocol names \
                cannot be (so do the figures through a witness's or an animation's presentation \
                time, where the compositor named that clock); the same three under wlr_screencopy. for frames that came through \
                that protocol, which are never pooled with the others; \
                pipewire.driver.signal_interval and the two \
                pipewire.follower lines, on the clock PipeWire reports; for a stream on a \
                sink's monitor, audio.monitor_stream.buffer_interval on the instrument's clock \
                and audio.monitor_stream.stream_time_interval on PipeWire's, and for the \
                stream that plays the marker, audio.play_stream.buffer_interval and \
                audio.play_stream.requested_to_written; the delay PipeWire reported for each \
                stream, audio.monitor_stream.reported_delay and \
                audio.play_stream.reported_delay, which are its figures and are marked \
                estimated and never measured; and audio.played_to_heard when both captures of \
                an audio loop are given; for a capture of `dsido screen animate`, \
                animation.deadline_to_commit and animation.commit_interval on the \
                instrument's clock and animation.presented_interval on the compositor's; \
                for a capture taken with --read-markers, <route>.marker_read, what looking \
                for a marker in each buffer cost; for a screen cast asked for the cursor as \
                metadata, portal_screencast.cursor.position_interval (between successive \
                buffers whose cursor position differs from the buffer before), \
                portal_screencast.cursor.image_interval (between successive buffers that \
                carried another cursor image) and portal_screencast.cursor.position_to_frame \
                (from a new position that came in a buffer with no frame to the next buffer \
                with one, which is as long as the screen stays unchanged and no latency), \
                and, with a `dsido` capture of a pointer motion given beside it, \
                portal_screencast.cursor.motion_to_position, from the motion being requested \
                to the first buffer after it whose cursor position differs, a motion no such \
                buffer followed before the next one having no length; and, when the captures of an \
                input-to-pixels measurement are given together, the glass.animation.<route>. \
                and glass.input.<route>. lines `dsitell glass` reports. The two legs \
                through the compositor's presentation time are computed only when the \
                compositor named the clock id the capture headers record for the instrument \
                (`dsitell help glass`), each then followed by a line that says it rests on \
                that check, with the clock id; otherwise they are listed under \"Not \
                computed\" with the reason. \
                For a capture of a screen cast the report ends with a \"Stream of\" part (the \
                JSON report's streams): The pixel format, DRM code and modifier the stream \
                settled on, the kind of its buffers and their data blocks, planes, chunk \
                strides and offsets, each Format it was handed with how many times it was \
                negotiated again, the states it entered, and the buffers a consumer held \
                and gave back (dsisee capture observe --hold-buffers). \
                Up to four rates are derived \
                from medians and marked estimated, the cursor's \
                portal_screencast.cursor.estimated_position_rate among them, which follows \
                the pointer's own motion and is no rate of the display. A duration whose two stamps are on different \
                clocks is not computed: it is listed under \"Not computed\" with the two clocks. \
                The time from a frame's presentation to its ready event is such a pair and is \
                always listed there when a capture has both. The age of a screen cast's frame, \
                portal_screencast.pts_to_arrival, is computed when the capture records the \
                compositor's presentation clock (wp_presentation's clock_id) and it is the \
                instrument's own clock, a pts later than its buffer's arrival being left out and \
                counted, and is listed there otherwise, with why. Given several captures, the \
                command pools their lengths only when every capture names the same machine \
                identifier and boot identifier; otherwise it prints why and exits 2. The exit \
                code is 0 when the report was written and 2 for a file that is not a capture, \
                an unknown schema version, or captures that cannot be combined. With --series one figure of one capture is followed over time. The report has the figure's distribution over the whole capture (count, minimum, median, 95th percentile, maximum and jitter, with the 99th percentile only from 100 lengths and the 99.9th only from 1000, since below that a nearest-rank percentile says no more than the maximum); the count of lengths longer than each --over threshold, or than ten times the median when none is given; the five longest lengths, each with when it ended, counted from the start of the capture, and the record that ended it; the rate at the start of the run against the rate at its end (the median count of the first quarter of the whole buckets and of the last, said to have fallen under 80 percent, and not compared with fewer than eight whole buckets); and a row for each bucket of time with its count, median, 95th percentile and maximum. A length is counted in the bucket it ended in, and a bucket in which none ended is listed with a count of 0, so that a stall and a rate that drifts are both visible. A figure is the same lengths `timing` lists under that name, found one record at a time. A capture that is a stream, as a run with --soak writes, is read in one pass and never held in memory: What is kept is eight bytes for each length of the figure and the lengths of the one open bucket, so the size of the file is no limit. Every other use of dsitell, `timing` without --series included, reads a capture whole, a stream too, and then needs memory of several times the file's size (an estimate, not measured): A stream of gigabytes is for --series. A stream with no closing line is read as far as it goes and said to be unclosed, a last line that is not whole is left out and said, and a stream that ended at its size cap says so. A name that is no such figure, or more than one capture, exits 2. With --series, --from and --until bound which lengths are counted, as offsets from the start of the capture, and --animation bounds them by the time the animation of another capture was presenting: From the first of its commits to the last, as the instrument stamped each. A capture that runs beside an animation and outlasts it records the still screen at its end, and those intervals are not the capture route's. A length is counted when it began at or after the start of the span and ended at or before its end, so one that reaches across a bound is left out, the interval that ends just after the last commit among them. The report states the span as offsets with where it comes from, and how many lengths were left out before it and after it; with both given, the span is what both allow. The buckets still count from the start of the capture, the first one listed is the one the span begins in, and the rate over the run is compared over the buckets the span covers whole. Under the table the report says when the first or the last bucket is partial, and how much of it is covered: The run or the span ended inside it, so its count is not that of a whole bucket; for a stream with no closing line it says that this is not known. An animation capture of another machine or boot, one with no commit of an animation, or --from not before --until exits 2, and so do these flags without --series. With --series the report also states what the capture's own watch says of the display session, where the capture holds one (the session-state records every command that records for a window writes): Which session was followed and how it was found, the instrument's own session where the command was started from outside the display session, and each span in which it was locked (logind's LockedHint), idle (IdleHint), not the active session (Active false) or had an output switched off (an output_power_mode of off), as offsets from the start of the capture with what was so in it. A capture route delivers little from a locked session with its display off, so a stall or a fall of the rate inside such a span is the session's: The report counts the lengths of the figure that reached into a span, says of each threshold how many of the lengths over it did, marks each of the longest that did, and says of a rate that fell whether the session was so in the part of the run it fell in. A length is taken to have begun its own length before the record that ended it arrived. With --exclude-locked those lengths are left out of everything the report counts, and a bucket that reaches into a span is no part of the rate over the run; without it they are counted and only named. A capture with no watch of its session has no such part in its report, and --exclude-locked then leaves nothing out: Nothing says the session was locked. For a stream the session's records are read in a pass of their own before the figure is followed, so the file is read twice. The JSON document has the same as session (seen with its away spans, lengths_while_away, excluded and rate_fell_while_away), count_while_session_away in each entry of over, and while_session_away in an entry of longest.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "loop",
        aliases: &[],
        category: Category::Timing,
        summary: "Pair an injection capture with a witness capture: The closed loop",
        syntax: "loop <injection capture> <witness capture>",
        args: &[
            (
                "<injection capture>",
                "The capture `dsido eis inject`, `dsido wlr inject` or `dsido kernel inject` \
                 wrote with --out.",
            ),
            (
                "<witness capture>",
                "The capture `dsisee input witness` wrote with --out, taken while the \
                 injection ran.",
            ),
        ],
        examples: &[
            "dsitell loop inject.json witness.json",
            "dsitell --json loop inject.json witness.json",
        ],
        needs: "Two capture files, taken on one machine since one boot. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The closed-loop measurement: `dsido` injected numbered steps and recorded when \
                it asked for each and when it was written, and `dsisee input witness` recorded \
                when each event arrived at a window. Both read the same clock when they ran on \
                one machine since one boot, so the command first checks that the two captures \
                name the same machine identifier and boot identifier, and stops with exit code \
                2 when they do not or when either lacks one: Nothing is paired across two \
                clocks. Each step a window can see (every step but the modifier state) is \
                paired with the first event of its kind, with its key or button and its state, \
                that arrived after the step was requested and before the injection capture's \
                window ended, and that no earlier step was paired with. A witness often runs \
                across several commands, and an event after that end is of later input, such \
                as the next command's: Such events are paired with no step, and their count is \
                events_after_injection, said in the text when a step went unseen. Nothing else \
                ties the two, so an event a person produced at that moment \
                with the same key would be taken for the step's; run the loop on a desktop \
                nobody is typing on. A touch step (touch_down, touch_motion, touch_up) is paired \
                by its touch point as well: The injector numbers its points and the compositor \
                gives each contact an id of its own in wl_touch, so the event a touch_down is \
                paired with says which id that point has at the window, and the point's \
                motions and its lift are paired only with events of that id, in the order they \
                came. A point whose touch_down was not seen has no id at the window, and its \
                later steps are paired with nothing. For an injection with a touch step the \
                report has a part of its own, whether or not a step went unseen (touch_reach): \
                Whether the witness window's seat had the touch capability during the \
                injection, which is from the first touch step being requested to the last \
                being written, read from the seat_capabilities records by when each arrived. \
                A seat that never had it then is said in those words, since no touch could \
                reach the window whichever surface it went down on, and a seat that said it \
                has touch only after the last step is said to have taken the device up too \
                late. Then whether the witness held a wl_touch (its seat_device records): One \
                it had asked for before the first step; one it asked for only after it, with \
                by how much; or none. A witness of a build from before 2026-11-28 records no \
                seat_device, asked for wl_touch once and kept it, and is said to be that; \
                where its seat lost the capability and gained it again before the injection \
                the report says the witness could not be sent the touch. The injection's own \
                part says, for the kernel route, how long after its device was created the \
                first event was written and how long after the last it was removed, and for \
                the libei route how many touch positions were sent inside a region of the \
                device and how many inside none, and for both the settle and the wait for a \
                witness's seat to have touch that came before the first step (settle and \
                touch_wait), which are in no figure. Measured, on the instrument's clock, as distributions: \
                loop.requested_to_delivered, from a step being requested to its event \
                arriving, which is the stack's response time; loop.sent_to_delivered, from \
                its having been written; loop.delivered_to_frame_callback and \
                loop.delivered_to_presented_told, from the event arriving to the witness being \
                told that the frame it committed in answer went out and was presented, which \
                are upper bounds, since they are when the witness was told. \
                loop.delivered_to_presented, to the time the compositor says the frame was \
                shown, has two clock names at its ends. It is computed in one case: The \
                compositor named, with wp_presentation's clock_id event, the clock id that \
                the witness capture's header records for the clock its instrument stamps \
                with. The two are then one clock, and the figure's line says that it rests \
                on that check and names the clock id. In every other case (no clock id \
                recorded, another id, a capture of a build from before the header recorded \
                it) it is listed under \"Not computed\" with the reason. \
                A step with no event is listed as not seen and is given no time. A compositor \
                delivers a key only to the window that has the keyboard focus, so the report \
                reads the witness's keyboard_enter and keyboard_leave records against the time \
                the key steps took, from the first being requested to the last being written, \
                and says plainly when the witness window was without the focus for all of \
                that time or for part of it, with how many of the key steps not seen were \
                written while it was: Those went to whatever had the focus, a permission \
                dialog for one, and their not being seen says nothing about the route. When \
                the window had the focus throughout, the report says the focus does not \
                explain a key that was not seen. It also says when the pointer never entered \
                the window. The loop ends where the event arrives and the witness answers. \
                `dsitell glass` goes on from there to the captured buffer that shows the \
                answer, given a witness taken with --markers and a capture taken with \
                --read-markers. The \
                exit code is 0 when every such step was seen, 1 when one was not, and 2 for a \
                file that is not a capture, two captures that share no clock, or captures that \
                are not an injection and a witness.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "glass",
        aliases: &[],
        category: Category::Timing,
        summary: "Pair marked frames with the captured buffers that show them: Input to pixels",
        syntax: "glass (<animation capture> | <injection capture> <witness capture>) <capture>",
        args: &[
            (
                "<animation capture>",
                "Of two captures, the first: The one `dsido screen animate` wrote with --out.",
            ),
            (
                "<injection capture> <witness capture>",
                "Of three captures, the first two: The one `dsido eis inject`, `dsido wlr \
                 inject` or `dsido kernel inject` wrote, and the one `dsisee input witness \
                 --markers` wrote while the injection ran.",
            ),
            (
                "<capture>",
                "The last: The one `dsisee capture probe --read-markers` or `dsisee capture \
                 observe --read-markers` wrote, taken while the window showed its markers.",
            ),
        ],
        examples: &[
            "dsitell glass animate.json capture.json",
            "dsitell glass inject.json witness.json capture.json",
            "dsitell --json glass animate.json capture.json",
        ],
        needs: "Two or three capture files, taken on one machine since one boot. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The time to the pixels. A window of the toolkit draws a screen marker whose \
                counter is the number of the frame it commits, and records the commit, its \
                frame callback and its presentation feedback; a capture taken with \
                --read-markers records the counter it read in each buffer. The command first \
                checks that every capture names the same machine identifier and boot \
                identifier, and stops with exit code 2 when they do not or when one lacks \
                either: Nothing is paired across two clocks. A frame is paired with the first \
                buffer that was decoded, shows the frame's counter and its emitter, and \
                arrived at or after the frame was committed. Nothing else ties the two, so \
                run one window of each kind at a time. The report names the capture route \
                the buffers came through, by its mechanism (ext-image-copy, wlr-screencopy or \
                portal-screencast), and what the pixels were read from. With two captures, \
                the animation form: For each frame, glass.committed_to_captured, from the \
                commit to the captured buffer that shows it arriving, and \
                glass.committed_to_presented_told, from the commit to the window being told \
                the frame was presented, which is an upper bound; and an account of the \
                frames. A frame between the first and the last the capture showed that no \
                buffer showed is counted by what the compositor said of it: Presented, and so \
                dropped by the capture route, unless a buffer that arrived between those of \
                the frames on either side was searched and not decoded, which may have shown \
                it and leaves it in doubt; not presented, because a later commit replaced \
                it; or nothing said. Frames before the first and after the last are outside \
                what the capture saw and are counted as that. A buffer that showed a frame an \
                earlier buffer had shown is counted as repeated. With three captures, the \
                input form: Each step of the injection is paired with its event as `dsitell \
                loop` pairs them, the event with the marked frame the witness committed in \
                answer, and that frame with its buffer, which gives, per step and as \
                distributions, glass.requested_to_delivered, glass.delivered_to_committed, \
                glass.committed_to_presented_told, glass.committed_to_captured, and \
                glass.requested_to_captured, the whole from the step being requested to the \
                captured buffer that shows its effect arriving. Every one of those is on the \
                instrument's clock, and each line names its clock. Two legs have at one end \
                the time the compositor says the frame was presented, on the clock the \
                compositor names: glass.committed_to_presented and \
                glass.presented_to_captured. They are computed in one case: The compositor \
                named that clock by POSIX id (wp_presentation's clock_id event), the header \
                of each capture involved records the id of the clock its instrument stamps \
                with, the ids are the same number, and the captures name one machine and \
                one boot. Ids are compared, never names. The figure's line then says that \
                it rests on that check and names the clock id. In every other case (no \
                clock id recorded, another id, a capture of a build from before the header \
                recorded it) the two are listed under \"Not computed\", with the two clocks \
                and the reason. The whole is measured from its two end stamps and is never \
                a sum of the legs. The time a buffer arrived is when the instrument was \
                handed it, so a figure that ends there includes the capture route's own \
                delivery, and with --read-markers the instrument's reading of each buffer \
                slows the request loop of the two Wayland routes by what the capture's \
                marker_read lines give. The exit code is 0 when, in the animation form, at \
                least one frame was captured and none that was presented was dropped or is \
                in doubt, and in the input form, every step was seen and its frame captured; 1 otherwise; and 2 \
                for a file that is not a capture, captures that share no clock, captures in \
                the wrong order or of the wrong kind, a witness capture taken without \
                --markers, or a capture that read markers through no route or through \
                several. `dsitell timing` given the same captures lists the figures as \
                glass.animation.<route>. and glass.input.<route>. lines. Buffers that arrived while the window was not presenting are counted apart: Those that arrived before the first marked frame was committed, and those that arrived after the last was committed, where they showed a frame again or were not decoded. A capture that outlasts an animation records the still screen, and such buffers are not counted as repeated. A buffer that is the first to show a frame is that frame's, whenever it arrived. A report in which no frame was paired with a buffer says why, under \"No frame was paired with a buffer\": The first of the things pairing needs that no buffer met. None was decoded, with how many showed no marker, showed one that was not decodable, or were not read; the buffers decoded carry the other emitter's markers; they carry counters the window did not commit, with both ranges, which is two runs; they have no record of their arrival; or each arrived before the commit of the frame it shows, with by how much for the nearest. It ends with what the capture's source was, as the capture recorded it: The window with its app id and title for a capture taken with --window, or the output. The JSON document has the same lines as frames.nothing_paired_because, which is absent when a frame was paired. Where one of the captures holds a watch of the display session (the reading capture's is taken, and the marked one's where the reading one has none), the report ends with what it says: Each span in which the session was locked, idle, not active or had an output switched off, and how many marked frames were committed and how many buffers were read in such a span, with how many of those were decoded and how many showed no marker. A frame that was not captured and a buffer with no marker in such a span are the session's and not the capture route's, since a lock screen or a blank display is what there was to capture. The JSON document has it as session.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "clipboard",
        aliases: &[],
        category: Category::Timing,
        summary: "Pair a clipboard set capture with a watcher's: The clipboard loop",
        syntax: "clipboard <set capture> <watch capture>",
        args: &[
            (
                "<set capture>",
                "The capture `dsido clipboard set` wrote with --out.",
            ),
            (
                "<watch capture>",
                "The capture `dsisee clipboard observe --read` wrote with --out, taken while \
                 the selection was held.",
            ),
        ],
        examples: &[
            "dsitell clipboard set.json watch.json",
            "dsitell --json clipboard set.json watch.json",
        ],
        needs: "Two capture files, taken on one machine since one boot. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The clipboard's closed loop. `dsido clipboard set` recorded the length and \
                the SHA-256 of the content it offered and when it made it the selection, and \
                `dsisee clipboard observe --read` recorded the length and the SHA-256 of what \
                it read and when. Both read the same clock when they ran on one machine since \
                one boot, so the command first checks that the two captures name the same \
                machine identifier and boot identifier, and stops with exit code 2 when they \
                do not or when either lacks one. A read of the same selection that ended after \
                the set, was whole, and has the driver's fingerprint is the driver's content \
                come back; no content is compared, since neither capture holds any. Measured \
                for each such read, on the instrument's clock, as distributions: \
                clipboard.set_to_seen, from the selection being asked for to the watcher being \
                told of it; clipboard.seen_to_received, from there to the content having \
                arrived whole, which is the offer-to-received time; clipboard.set_to_received, \
                the round trip from the selection being asked for to its content having \
                arrived whole at the watcher; and \
                clipboard.read_requested_to_send_asked, from the watcher asking for the \
                content to the driver being asked for it. Beside them, from each capture \
                alone: clipboard.send_asked_to_written, how long the driver took to write the \
                content each time, and clipboard.read_requested_to_first_byte and \
                clipboard.read_requested_to_ended for every read the watcher made. A \
                selection that was already there when the watcher bound is marked `initial` \
                in the watch, and a read of it gets neither clipboard.set_to_seen nor \
                clipboard.set_to_received: The watcher did not see it being set, and the \
                time it was told of it is the time it connected. Start the watcher before \
                the set for those two figures. A read \
                after the set that is not whole or has another fingerprint is listed by its \
                record index and is given no time. The two captures may come through \
                different routes, a set through wlr-data-control and a watch through the \
                portal for one. The exit code is 0 when the content came back whole at least \
                once, 1 when it did not, and 2 for a file that is not a capture, two captures \
                that share no clock, or captures that are not a clipboard set and a clipboard \
                watch. `dsitell timing` given both captures lists the same figures.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "audio",
        aliases: &[],
        category: Category::Timing,
        summary: "Pair an audio play capture with a monitor stream's: The audio loop",
        syntax: "audio <play capture> <stream capture>",
        args: &[
            (
                "<play capture>",
                "The capture `dsido audio play` wrote with --out.",
            ),
            (
                "<stream capture>",
                "The capture `dsisee audio stream` wrote with --out, taken on the same sink \
                 while the driver played.",
            ),
        ],
        examples: &[
            "dsitell audio play.json stream.json",
            "dsitell --json audio play.json stream.json",
        ],
        needs: "Two capture files, taken on one machine since one boot. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The audio loop. `dsido audio play` recorded, for each marker it played, the \
                buffer the marker began with and when that buffer was handed to the graph, and \
                `dsisee audio stream` recorded each marker its detector found in what the \
                sink's monitor carried, with the time its first frame arrived. Both read the \
                same clock when they ran on one machine since one boot, so the command first \
                checks that the two captures name the same machine identifier and boot \
                identifier, and stops with exit code 2 when they do not or when either lacks \
                one: Nothing is paired across two clocks. A marker heard answers a marker \
                played when its first frame arrived at or after the time the marker's buffer \
                was handed to the graph and before the next marker's was, and each marker \
                heard answers one at most. Nothing else ties the two, so run one driver at a \
                time. Three kinds of figure follow, kept apart, each with its clock. Measured, \
                on the instrument's clock, as a distribution over the markers of the run: \
                audio.played_to_heard, from the buffer that begins a marker being handed to \
                the graph to the marker's first frame arriving on the monitor. Its far end is \
                worked out from the arrival of the buffer that holds the frame, so each value \
                is uncertain by one buffer period of the monitor stream at worst, which the \
                report gives with each pair and as the largest among them. Reported by \
                PipeWire and not measured here: audio.play_stream.reported_delay, the delay \
                the play stream's time report gave with the buffer that began each marker, \
                and audio.monitor_stream.reported_delay, the delay the monitor stream's gave \
                with the buffer that held each marker's first frame, both converted from \
                ticks at the rate the same report gave. No reported delay is added to a \
                measured time or taken from it. Not computed: Any duration between a time \
                PipeWire gave a buffer and the instrument's arrival time for it, since the two \
                are on two clocks. The report also gives, for each stream, the format offered \
                and the format chosen, the node it was linked to, the states it went through \
                and its buffers, and says whether both streams were linked to one node, since \
                a marker played into one sink is not heard on another's monitor. A marker \
                that was not heard is listed and given no time, and a marker heard that \
                answers none is listed by its record index. Neither capture holds any sound. \
                The exit code is 0 when every marker played was heard, 1 when one was not or \
                none was played, and 2 for a file that is not a capture, two captures that \
                share no clock, or captures that are not an audio play and an audio stream. \
                `dsitell timing` given both captures lists audio.played_to_heard too, and \
                given either lists that stream's own lines.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "compare",
        aliases: &[],
        category: Category::Compare,
        summary: "Compare two captures: A baseline and a candidate",
        syntax: "compare <baseline> <candidate> [--fail-on <class>[,<class>...]] \
                 [--timing-threshold <percent>] [--timing-min-count <count>] [--junit <file>]",
        args: &[
            ("<baseline>", "The capture the other is measured against."),
            (
                "<candidate>",
                "The capture that is compared with the baseline. Both are captures any dsisee \
                 or dsido command wrote, or bundles of them.",
            ),
            (
                "--fail-on <class>[,<class>...]",
                "Exit 1 when the candidate regresses in one of these classes: findings, health, \
                 coverage, interfaces, timing, or all for every class. Without it the command \
                 exits 0 whatever differs.",
            ),
            (
                "--timing-threshold <percent>",
                "How many percent longer the candidate's median has to be than the baseline's \
                 to count as a timing regression. Default 25.",
            ),
            (
                "--timing-min-count <count>",
                "How many measured values both medians have to rest on to count as a timing \
                 regression. Default 5.",
            ),
            (
                "--junit <file>",
                "Write a JUnit XML report with one test case per class of regression.",
            ),
        ],
        examples: &[
            "dsitell compare before.json after.json",
            "dsitell --json compare sway.json hyprland.json",
            "dsitell compare baseline.json candidate.json --fail-on health,findings",
            "dsitell compare baseline.json candidate.json --fail-on all --junit compare.xml",
            "dsitell compare a.json b.json --fail-on timing --timing-threshold 10",
        ],
        needs: "Two capture files. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Reads each capture by itself, with the lenses `health` and `timing` use, and sets \
                the two readings side by side. Reported, in this order: The two captures and the \
                desktop each names; how their clocks stand to each other; the environment and \
                versions (the tool, the compositor and what its version command printed, the \
                process on the Wayland socket, the session variables, the transports found, \
                libei and libeis at run time, the portal backends on the bus); how each \
                dissector fared; what the Wayland registry advertises, by interface and \
                version; the portal's interfaces with their versions; every property of the \
                portal's RemoteDesktop, ScreenCast and InputCapture interfaces, with the names \
                of the bits of the four that are bitmasks; the state of each function and each \
                route; the findings gained and lost; and every timing figure either capture \
                has, as median and count, with the difference. The text lists what differs and \
                counts what is the same; the JSON form has every row. Nothing is called missing \
                on a side that did not look: When a dissector did not run in one capture, or the \
                portal was not running there so that its interfaces were not read, what it \
                reads is not compared and that is said. A function or route that was examined \
                in the baseline and is not examined in the candidate is a change of coverage \
                and never a worse state. Timing: Each capture is timed by \
                itself, and a figure is a length measured inside one capture, so figures from \
                two machines or two boots are set side by side and the report says which they \
                come from (one machine and one boot, one machine and two boots, two machines, \
                or not known when an identifier is absent). A difference is the candidate's \
                median less the baseline's, with the ratio. No stamp of one capture is ever set \
                against a stamp of the other. No difference is taken when the two captures have \
                a figure on different clocks, or when the figure is time a person took to \
                answer a dialog; those are listed as not compared, with the reason, beside what \
                each capture's own timing report refused to compute. The 95th percentile is \
                compared only when both figures have 20 values or more and the 99th with 100, \
                since with fewer the nearest-rank percentile is the maximum. Regressions are \
                listed apart from differences, in five classes. findings: The candidate raises \
                a finding of severity notice or problem that the baseline does not. health: A \
                function or a route is in a worse state, in the order working, present, \
                absent, broken. coverage: A function or route the baseline examined is not \
                examined in the candidate, or a dissector that ran in the baseline did not. \
                interfaces: A Wayland global or portal interface the baseline advertises is \
                absent from the candidate or advertised at a lower version. timing: A median \
                that rests on --timing-min-count values or more in both captures is longer in \
                the candidate by more than --timing-threshold percent; the two numbers are a \
                policy, and the report prints them. The exit code is 0 when the comparison was \
                made and no class named with --fail-on has a regression, 1 when one has, and 2 \
                for a file that is not a capture or has a schema version this build does not \
                read. In the JUnit report each class is one test case: It fails when it was \
                named with --fail-on and has a regression, passes when it was named and has \
                none, and is skipped, with what was found, when it was not named or when the \
                two captures gave it nothing to compare.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "matrix",
        aliases: &[],
        category: Category::Compare,
        summary: "Set several captures side by side, one column each",
        syntax: "matrix [--markdown] [--all-timings] <capture>...",
        args: &[
            (
                "<capture>...",
                "Capture files, one column each, in the order given.",
            ),
            (
                "--markdown",
                "Print a Markdown document with one table each for health, findings and timing.",
            ),
            (
                "--all-timings",
                "Also list capture.window, instrument.process_cpu and the dissector.<name> \
                 figures, which are about the instrument's own run.",
            ),
        ],
        examples: &[
            "dsitell matrix sway.json gnome.json kde.json",
            "dsitell matrix --markdown sway.json gnome.json kde.json > matrix.md",
            "dsitell --json matrix captures/*.json",
        ],
        needs: "One or more capture files. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "One column per capture, headed by the desktop the capture's records name: The \
                compositor and the first line its version command printed, or that the desktop \
                is not recorded. The rows: Each function and, under it, each of its routes, \
                with the state `dsitell health` gives it in that capture; each finding at \
                least one capture raises, with which raise it; and each timing figure at least \
                one capture has, as its median and the number of values under it. A cell with \
                \"-\" means the capture has no records for the figure. Every cell is read from \
                its own capture, and nothing is computed across columns, so captures of \
                different machines and boots stand side by side. Each column carries a clock \
                number: Columns with the same number name one machine and one boot, and a \
                capture that lacks an identifier has a number of its own. A figure that \
                different captures have on different clocks is marked, and one that is a \
                person's time is marked. The figures about the instrument's own run are left \
                out unless --all-timings is given. With --json the output is the matrix as one \
                document, which also has the 95th percentile of a figure with 20 values or \
                more. --markdown and --json together print the JSON. The exit code is 0 when \
                the matrix was written and 2 for a file that is not a capture or has a schema \
                version this build does not read.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "replay",
        aliases: &[],
        category: Category::Compare,
        summary: "Read a capture again with this build's lenses",
        syntax: "replay [--out <file>] [<capture>...]",
        args: &[
            (
                "[<capture>...]",
                "Capture files. With none, or with \"-\", the capture is read from standard \
                 input. Each is read again by itself.",
            ),
            (
                "--out <file>",
                "Write the capture with this build's reading beside its records, as a `replay` \
                 member. Only with one capture.",
            ),
        ],
        examples: &[
            "dsitell replay old-capture.json",
            "dsitell --json replay old-capture.json",
            "dsitell replay bundle.json --out reread.json",
        ],
        needs: "A capture file. Nothing else.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "A capture holds what the machine said and no interpretation, so a capture an \
                older build took can be interpreted by a newer one. This command does that and \
                says what it did: Which program and version wrote the capture, in which format \
                version, and which version reads it; how many records each mechanism has, and \
                which mechanisms this build has no lens for, whose records are in the capture \
                and were passed over; then the health summary and the timing report as this \
                build works them out. When the file carries a reading an earlier command stored \
                in it (the `health` member `dsisee check` and `dsitell bundle` add), the \
                command sets that reading against this build's and lists each function and \
                route whose state differs, the line under \"Also looked for\" when its state \
                differs or the stored reading has none, each finding raised now and not then, \
                and each raised then and not now. A stored reading is never used in place of the \
                records. What is read again is the records, through the lenses; the parsing a \
                dissector did when it took the capture is not done again, since the capture \
                holds its result. This build reads capture format v1. A capture in another \
                format version is refused whole, with the version found, the program that \
                wrote it and the versions this build reads, and the exit code is 2: Reading \
                part of a document whose members may have changed meaning would give a wrong \
                reading with no sign of it. Nothing is sent to a desktop; `dsido replay` is the \
                command that sends a capture's action again. The exit code is 0 when every \
                capture was read again and 2 otherwise.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "bundle",
        aliases: &[],
        category: Category::Bundle,
        summary: "Write a redacted copy of a capture, with its health summary",
        syntax: "bundle <capture> --out <file> [--redact-app-ids]",
        args: &[
            (
                "<capture>",
                "The capture file to redact, or \"-\" for standard input.",
            ),
            ("--out <file>", "The file the bundle is written to."),
            (
                "--redact-app-ids",
                "Also replace the application identifiers of the windows a capture taken with --window lists (<app-id-ID>). Without it they are kept, since they name programs and no person, and the bundle says that they were.",
            ),
        ],
        examples: &[
            "dsitell bundle capture.json --out bundle.json",
            "dsisee --json observe | dsitell bundle - --out bundle.json",
            "dsitell bundle window.json --out bundle.json --redact-app-ids",
        ],
        needs: "A capture file, and somewhere to write.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Writes a copy of the capture in which fifteen kinds of value are replaced with \
                placeholders: login names (<user-ID>), user identifiers (<uid-ID>), group \
                identifiers (<gid-ID>), host names (<host-ID>), the machine identifier \
                (<machine-id-ID>), home directory paths (<home-ID>), login session identifiers \
                (<session-ID>), bus unique names (<bus-ID>), the identifier KWin gives an output \
                (<output-id-ID>), MAC addresses (<mac-ID>), IPv4 addresses (<ipv4-ID>), IPv6 \
                addresses (<ipv6-ID>), mail addresses (<mail-ID>), window titles (<title-ID>) \
                and the titles PipeWire holds of a stream (<media-title-ID>). ID is a tag of \
                eight or more hexadecimal digits, the start of a \
                keyed SHA-256 of the value replaced, so the same real value always becomes the \
                same placeholder and different values different ones. A machine identifier \
                has one placeholder in every bundle and every set, so two captures bundled \
                apart still say whether they name one machine, and two machines never read \
                alike. The other kinds are keyed with the machine identifier, which the \
                bundle no longer holds, so a guess at a login name or a user identifier \
                cannot be checked against a tag; a capture that names no machine is keyed \
                with its own content. Values are learned from the capture header, from the \
                fields logind, PipeWire and the kernel input dissector put them in, and from \
                shapes anywhere in the text: Paths under /home/, /Users/ and /run/user/, the \
                systemd units of a user and of a session, UID= and GID=, and bus names. The \
                superuser is never replaced: The login name root, the user identifier 0, the \
                group identifier 0 and the home directory /root name nobody and stay as they \
                are wherever they stand, so that a reader, and the health summary of the \
                bundle, can still see that something belongs to the superuser, as the owner \
                of /dev/uinput does. The other values are then replaced wherever they stand as a whole word: In a \
                record's member, in the kind of its resource, and in every key, every text \
                value and every byte value that is text of its payload. A login name, a host \
                name and the machine identifier are matched without regard to the case of \
                ASCII letters, and the machine identifier also in the spelling of a UUID, with \
                dashes. A text in which every slash is written as a backslash and a slash, as \
                a program's JSON output has it, is read with plain slashes and written back as \
                it was spelled. Nothing in a capture's header says where the user's home is, \
                so a home directory elsewhere than /home and /Users is found only by \
                the login name in it. The four kinds of address are told by their shape alone \
                and replaced wherever one stands, whoever's it is: The mail address of a \
                program's author in a property the program set is replaced like any other. \
                Four numbers with dots that read as a version (after the word version, in a \
                field named as one, or joined to a name) are left, and so are addresses that \
                name no machine: Loopback, unspecified and broadcast addresses and netmasks. \
                A user, group or session identifier is replaced in the fields known to hold \
                one and inside the paths and unit names that name one, and a stream's title in \
                the fields media.name, media.title and window.title only. A byte value that \
                is not text is kept as recorded. A numeric identifier in a field becomes the \
                placeholder's text. Kept, and said to be in the bundle: The boot identifier, \
                process identifiers, paths outside a home directory, names of programs and \
                outputs, a monitor's make, model, serial number and EDID as an output \
                interface sent them, input devices as the kernel lists them, the wall-clock \
                time and each record's time since the machine started (which together give \
                the time it was started), the cookie of the PipeWire core, the locale a \
                program runs in, and a value spelled another way than it was learned in \
                (percent-encoded, in hexadecimal or in base64). \
                A `summary` a dsisee command added to the capture is not carried over. The \
                bundle is still a capture, so every dsitell command reads it; it gains two \
                members, `redaction` (each kind, how many distinct values and how many places) \
                and `health` (the health summary and findings of the redacted capture). The \
                command prints the same counts. Where a learned value was left because it is \
                part of a longer word, the last line it prints begins with LOOK THESE OVER and \
                says how many such places there are, of which kinds; the JSON document has the \
                sum as `left_inside_longer_words`. Redaction is a best effort: Read the bundle \
                before sending it. The exit code is 0 when the bundle was written and 2 \
                otherwise. The titles of the windows a capture taken with --window lists are what other programs were showing, a document's name or a terminal's prompt, and are replaced: In the toplevel records, in the record of the source, and wherever else one stands whole or as a word, as in what was asked for when a window was named by its title. The application identifiers of those windows are kept unless --redact-app-ids is given, and the statement of what was kept names them and the flag; with the flag they are a sixteenth kind in the counts. Never replaced are a window's identifier, which its compositor made up, and the titles and application identifiers of the toolkit's own two windows, so that a reader still sees which window a capture took.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "scrub",
        aliases: &[],
        category: Category::Bundle,
        summary: "Write a redacted copy of a directory of captures, with a manifest",
        syntax: "scrub <directory> --out <directory> [--redact-app-ids]",
        args: &[
            (
                "<directory>",
                "The directory that holds the captures. Its `.json` and `.jsonl` files that \
                 are captures are taken; its subdirectories are not entered.",
            ),
            (
                "--out <directory>",
                "The directory the redacted copies and MANIFEST.json are written to. It is \
                 created when it is not there, and has to be another directory than the first.",
            ),
            (
                "--redact-app-ids",
                "Also replace the application identifiers of the windows the set's captures list, as for `bundle`.",
            ),
        ],
        examples: &[
            "dsitell scrub captures/ --out publishable/",
            "dsitell --json scrub captures/ --out publishable/",
        ],
        needs: "A directory of capture files, and somewhere to write.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "The publishable form of a set of captures. Every `.json` and `.jsonl` file of \
                the directory that is a capture is redacted as `dsitell bundle` redacts one. \
                Whether a file is one document or the stream a long run writes is read from \
                its content and not from its name, and a copy is always one document: The \
                copy of `soak.jsonl` is written as `soak.json`, with a `stream` member that \
                says whether the stream was closed. A set differs from a bundle in one way \
                that matters: \
                The values are learned from all the \
                captures before any is redacted, so a login name one capture holds in a known \
                field is replaced where another has it only in passing, and one real value \
                becomes one placeholder in every file, also when the set names several \
                machines. Two captures of one machine still name one machine, which is what \
                `timing`, `loop`, `clipboard` and `compare` decide a shared clock by, and a \
                machine has the placeholder a bundle of one of its captures gives it. Each copy is \
                written under its own file name, with the same replacement applied to the name \
                (a host name in a file name is replaced too), and is a capture every dsitell \
                command reads, with three more members: `redaction`, the counts for the whole \
                set, `redaction_covers`, which says so, and `health`. MANIFEST.json lists each \
                file written with its size in bytes, the SHA-256 of its bytes, its record \
                count and the tool that took the capture, then the redaction counts and what \
                is kept, and how many files of the directory were not taken. The names of \
                files that were not taken are printed and are not in the manifest, since a \
                name can hold what the redaction is for. A file that is not a capture, or is \
                in a format version this build does not read, is not copied in any form, and \
                neither is a file with another extension. The \
                command stops, and writes nothing, when the directory holds no capture, when \
                a file it would write is already there, or when two captures would get the \
                same name, as `a.json` and `a.jsonl` would. The last line printed begins with \
                LOOK THESE OVER when a learned value was left inside a longer word anywhere in \
                the set. Redaction is a best effort: Read the copies before publishing them. \
                The exit code is 0 when the set was written and 2 otherwise. Window titles are replaced across the set as every other kind is, and --redact-app-ids replaces the application identifiers of listed windows too, as for `bundle`; the manifest's redaction counts and its statement of what was kept say which.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "findings",
        aliases: &[],
        category: Category::Health,
        summary: "List the catalog of findings, or explain one",
        syntax: "findings [<id>] [--markdown]",
        args: &[
            (
                "[<id>]",
                "A finding identifier, for example PORTAL-001, to explain that one.",
            ),
            (
                "--markdown",
                "Print the whole catalog as docs/reference/findings.md is written.",
            ),
        ],
        examples: &[
            "dsitell findings",
            "dsitell findings PORTAL-001",
            "dsitell --json findings",
        ],
        needs: "Nothing.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Prints the built-in catalog: every finding `dsitell health` can raise, with its \
                identifier, severity, one-line statement, the condition in the records that \
                raises it, what it means and what to do. It reads no capture. An identifier \
                never changes meaning once released. An identifier that is not in the catalog \
                exits 2.",
        layer: None,
        maturity: None,
    },
    CommandDoc {
        name: "help",
        aliases: &[],
        category: Category::Info,
        summary: "Show command help (this output)",
        syntax: "help [command]",
        args: &[("[command]", "A command (\"health\") for its full help.")],
        examples: &["dsitell help", "dsitell help health"],
        needs: "Nothing.",
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
        notes: "Without an argument, lists all commands grouped by category. With a command \
                name, shows its syntax, arguments, examples, notes, what it needs and its gates.",
        layer: None,
        maturity: None,
    },
];

const EXIT_CODES_HELP: &str = "EXIT CODES:
  0  the command ran; for `health` no examined function is broken, for
     `loop` every injected step was seen by the witness, for `clipboard`
     the content came back whole, for `audio` every marker played was
     heard, and for `compare` no class named with --fail-on has a
     regression
  1  `health`: An examined function is broken (or absent, with
     --fail-on-absent). `loop`: A step was not seen by the witness.
     `clipboard`: The content did not come back. `audio`: A marker played
     was not heard. `compare`: The candidate regresses in a class named
     with --fail-on
  2  a file is not a capture, has a schema version this build does not
     know, could not be read or written, captures could not be combined,
     or the command line could not be parsed
  With --json, a failure also prints {\"error\": {\"kind\", \"message\"}} on
  standard output.
  141  the reader of standard output closed the pipe, as `| head` does

";

const EXIT_CODES_LINE: &str = "Exit codes: 0 ran (health: Nothing examined is broken; loop: Every \
                               step was seen; compare: No regression in a class named with \
                               --fail-on), 1 health found a broken function, loop a step that \
                               was not seen, clipboard no content that came back, audio a \
                               marker that was not heard, or compare a regression it was told \
                               to fail on, 2 bad input or bad command line\n";

fn help_pages() -> HelpPages {
    HelpPages {
        bin: BIN,
        commands: COMMANDS,
        full_help,
    }
}

/// Compact command summary appended to `dsitell --help`.
fn after_help() -> String {
    let mut out = String::with_capacity(2048);
    out.push_str("COMMANDS:\n");
    out.push_str("  dsitell reads captures written by dsisee. It never touches the live system.\n");
    out.push_str(
        "  Run `dsitell help` for full documentation or `dsitell help <cmd>` for details.\n\n",
    );

    out.push_str(&help::command_table(COMMANDS));
    out.push_str(EXIT_CODES_HELP);

    out.push_str("EXAMPLES:\n");
    out.push_str("  dsisee observe --out capture.json\n");
    out.push_str("  dsitell health capture.json\n");
    out.push_str("  dsitell timing capture.json\n");
    out.push_str("  dsitell loop inject.json witness.json\n");
    out.push_str("  dsitell glass animate.json capture.json\n");
    out.push_str("  dsitell audio play.json stream.json\n");
    out.push_str("  dsitell compare before.json after.json --fail-on health,findings\n");
    out.push_str("  dsitell matrix sway.json gnome.json kde.json\n");
    out.push_str("  dsitell bundle capture.json --out bundle.json\n");
    out.push_str("  dsitell scrub captures/ --out publishable/\n");

    out
}

/// Full help listing for `dsitell help`.
fn full_help() -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(
        "dsitell - read captures: health, findings, timing, comparison, replay, redacted copies\n\n",
    );
    out.push_str("Usage: dsitell [--json] <command> [<capture>...]\n");
    out.push_str("Run `dsitell --help` for global flags. Run `dsitell help <cmd>` for details.\n");
    out.push_str("─────────────────────────────────────────────────────────────────────\n\n");

    out.push_str(&help::command_listing(COMMANDS));

    out.push_str("dsitell reads files and standard input. It connects to nothing.\n");
    out.push_str(EXIT_CODES_LINE);

    out
}

/// Why a command could not do its work. Each of these ends the process with
/// exit code 2: the input or the command line was at fault, and nothing was
/// learned about a desktop.
#[derive(Debug)]
struct Stopped {
    kind: &'static str,
    message: String,
}

impl From<ReadFault> for Stopped {
    fn from(fault: ReadFault) -> Self {
        let message = match when_a_capture_is_there(&fault) {
            Some(advice) => format!("{fault}. {advice}"),
            None => fault.to_string(),
        };
        Self {
            kind: fault.kind(),
            message,
        }
    }
}

/// What to do about a file that is not there, is empty or is cut off, which
/// is what a capture is before the command that takes it has written it. It
/// says when a capture comes to be at its path and never that a command is
/// running, which nothing here can know.
fn when_a_capture_is_there(fault: &ReadFault) -> Option<&'static str> {
    match fault {
        ReadFault::Absent { .. } => Some(
            "A capture that is written whole appears at its path when the command that takes it \
             ends, which with --duration is after the time asked for: Read it after that command \
             has ended. Only a capture taken with --soak is written as it goes, and can be read \
             before its command ends",
        ),
        ReadFault::Empty { .. } => Some(
            "A capture that is written whole is written when the command that takes it ends, \
             which with --duration is after the time asked for, and a file a shell made for that \
             command's output is empty until then: Read it after that command has ended",
        ),
        ReadFault::CutOff { .. } => Some(
            "That is what a file holds while a capture is being written to it, and what is left \
             when the writing was ended early: Read it again after the command that writes it \
             has ended, and take the capture again if it is still cut off then",
        ),
        ReadFault::Unreadable { .. }
        | ReadFault::NotACapture { .. }
        | ReadFault::UnknownSchema { .. } => None,
    }
}

impl From<ClockMismatch> for Stopped {
    fn from(mismatch: ClockMismatch) -> Self {
        Self {
            kind: "clock_mismatch",
            message: mismatch.to_string(),
        }
    }
}

impl Stopped {
    fn output(error: &anyhow::Error) -> Self {
        Self {
            kind: "output",
            message: format!("{error:#}"),
        }
    }

    fn usage(message: String) -> Self {
        Self {
            kind: "usage",
            message,
        }
    }
}

#[derive(Serialize)]
struct ErrorDocument<'a> {
    error: ErrorBody<'a>,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    kind: &'a str,
    message: &'a str,
}

/// What a command concluded, for the exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// The command ran, and nothing it is asked to fail on was found.
    Clear,
    /// `health` found a state it fails on, `loop` a step the witness did not
    /// see, or `compare` a regression it was told to fail on.
    Failing,
}

pub fn run_cli() {
    let cli = Cli::parse();
    let code = match dispatch(&cli) {
        Ok(Verdict::Clear) => 0,
        Ok(Verdict::Failing) => 1,
        Err(stopped) => {
            eprintln!("error: {}", stopped.message);
            if cli.json {
                // Nothing useful can be done if standard output is gone too.
                let _ = report::print_json(&ErrorDocument {
                    error: ErrorBody {
                        kind: stopped.kind,
                        message: &stopped.message,
                    },
                });
            }
            2
        }
    };
    std::process::exit(code);
}

fn dispatch(cli: &Cli) -> Result<Verdict, Stopped> {
    match &cli.command {
        Command::Health(args) => run_health(args, cli.json),
        Command::Timing(args) => run_timing(args, cli.json),
        Command::Loop(args) => run_loop(args, cli.json),
        Command::Glass(args) => run_glass(args, cli.json),
        Command::Clipboard(args) => run_clipboard(args, cli.json),
        Command::Audio(args) => run_audio(args, cli.json),
        Command::Compare(args) => run_compare(args, cli.json),
        Command::Matrix(args) => run_matrix(args, cli.json),
        Command::Replay(args) => run_replay(args, cli.json),
        Command::Bundle(args) => run_bundle(args, cli.json),
        Command::Scrub(args) => run_scrub(args, cli.json),
        Command::Findings(args) => run_findings(args, cli.json),
        Command::Help { command } => help::print_help(&help_pages(), command)
            .map(|()| Verdict::Clear)
            .map_err(|e| Stopped::usage(e.to_string())),
    }
}

/// Read every capture named, or standard input when none is. Each comes back
/// with the name it is reported under.
fn read_captures(paths: &[PathBuf]) -> Result<Vec<(String, Capture)>, Stopped> {
    let standard_input = [PathBuf::from(capture::STANDARD_INPUT)];
    let paths = if paths.is_empty() {
        &standard_input[..]
    } else {
        paths
    };
    paths
        .iter()
        .map(|path| read_capture(path).map(|capture| (source_name(path), capture)))
        .collect()
}

/// Read one capture. Standard input is read only when something is piped
/// into it: At a terminal the command would sit waiting for a person to type
/// a capture, so it says what it needs and stops.
fn read_capture(path: &Path) -> Result<Capture, Stopped> {
    if path.as_os_str() == capture::STANDARD_INPUT && std::io::stdin().is_terminal() {
        return Err(Stopped::usage(
            "no capture was given. Name a capture file, or pipe one in on standard input"
                .to_owned(),
        ));
    }
    Ok(capture::read(path)?)
}

fn source_name(path: &Path) -> String {
    if path.as_os_str() == capture::STANDARD_INPUT {
        "standard input".to_owned()
    } else {
        path.display().to_string()
    }
}

fn print_document<T: Serialize>(document: &T) -> Result<(), Stopped> {
    report::print_json(document).map_err(|e| Stopped::output(&e))
}

/// One capture's summary in the JSON document of `health`.
#[derive(Serialize)]
struct HealthOfCapture<'a> {
    source: &'a str,
    tool: &'a str,
    tool_version: &'a str,
    timestamp: Option<&'a str>,
    records: usize,
    #[serde(flatten)]
    health: &'a HealthSummary,
}

#[derive(Serialize)]
struct HealthDocument<'a> {
    fail_on_absent: bool,
    captures: Vec<HealthOfCapture<'a>>,
}

/// The lines above a capture's summary: what was read, so that a summary is
/// never mistaken for a look at the machine it is being read on.
fn capture_heading(source: &str, capture: &Capture) -> String {
    let ran = capture
        .dissectors
        .iter()
        .filter(|d| d.status == OutcomeStatus::Ran)
        .count();
    format!(
        "=== Health of the capture {source} ===\n{} {}, closed {}; {} records; {} of {} dissectors \
         ran\nThis is a reading of the capture. Nothing on this machine was looked at.\n",
        capture.tool,
        capture.tool_version,
        capture
            .timestamp
            .as_deref()
            .unwrap_or("at a time not recorded"),
        capture.records.len(),
        ran,
        capture.dissectors.len()
    )
}

/// How a function's state counts in a `JUnit` report.
enum JunitVerdict {
    Passed,
    Failed,
    Skipped,
}

fn junit_verdict(state: State, fail_on_absent: bool) -> JunitVerdict {
    match state {
        State::Broken => JunitVerdict::Failed,
        State::Absent if fail_on_absent => JunitVerdict::Failed,
        State::Working | State::Present | State::Absent => JunitVerdict::Passed,
        State::NotExamined | State::TriedFailed | State::Assumed => JunitVerdict::Skipped,
    }
}

/// The `JUnit` report of some summaries: one test case per function. With
/// more than one capture the case is named after its capture too.
fn junit_of(summaries: &[(String, HealthSummary)], fail_on_absent: bool) -> JunitReport {
    let mut junit = JunitReport::new("dsitell health");
    for (source, summary) in summaries {
        for function in &summary.functions {
            let name = if summaries.len() == 1 {
                function.function.key().to_owned()
            } else {
                format!("{source}: {}", function.function.key())
            };
            let why = function
                .statements
                .iter()
                .chain(function.routes.iter().flat_map(|r| &r.statements))
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            let message = format!("{}: {why}", function.state.label());
            match junit_verdict(function.state, fail_on_absent) {
                JunitVerdict::Passed => junit.add(&name, Duration::ZERO, None),
                JunitVerdict::Failed => junit.add(&name, Duration::ZERO, Some(message)),
                JunitVerdict::Skipped => junit.add_skipped(&name, message),
            }
        }
    }
    junit
}

fn run_health(args: &HealthArgs, json: bool) -> Result<Verdict, Stopped> {
    let captures = read_captures(&args.captures)?;
    let animation = args.animation.as_deref().map(read_animation).transpose()?;
    let summaries: Vec<(String, HealthSummary)> = captures
        .iter()
        .map(|(source, capture)| {
            let presenting = animation
                .as_ref()
                .map(|animation| animation.span_for(source, &capture.clock))
                .transpose()?;
            Ok((
                source.clone(),
                health::interpret_within(capture, presenting.as_ref()),
            ))
        })
        .collect::<Result<_, Stopped>>()?;

    if let Some(path) = &args.junit {
        std::fs::write(path, junit_of(&summaries, args.fail_on_absent).to_xml()).map_err(|e| {
            Stopped {
                kind: "output",
                message: format!("writing the JUnit report to '{}': {e}", path.display()),
            }
        })?;
        if !json {
            eprintln!("junit report: {}", path.display());
        }
    }

    if json {
        print_document(&HealthDocument {
            fail_on_absent: args.fail_on_absent,
            captures: captures
                .iter()
                .zip(&summaries)
                .map(|((source, capture), (_, health))| HealthOfCapture {
                    source,
                    tool: &capture.tool,
                    tool_version: &capture.tool_version,
                    timestamp: capture.timestamp.as_deref(),
                    records: capture.records.len(),
                    health,
                })
                .collect(),
        })?;
    } else {
        for ((source, capture), (_, summary)) in captures.iter().zip(&summaries) {
            println!("{}", capture_heading(source, capture));
            println!("{}", health::to_text(summary));
        }
    }

    let failing = summaries
        .iter()
        .any(|(_, summary)| summary.fails(args.fail_on_absent));
    Ok(if failing {
        Verdict::Failing
    } else {
        Verdict::Clear
    })
}

/// The header of a capture that says when an animation presented, and the
/// span it gives. A stream is read in one pass and never held whole.
struct AnimationRead {
    source: String,
    clock: crate::timing::ClockIdentity,
    span: soak::Span,
}

fn read_animation(path: &Path) -> Result<AnimationRead, Stopped> {
    let source = source_name(path);
    let (clock, presenting) =
        if path.as_os_str() != capture::STANDARD_INPUT && capture_stream::file_is_stream(path) {
            let mut presenting = soak::Presenting::default();
            let scanned = capture_stream::scan_file(path, |_, _, record| presenting.feed(&record))?;
            (scanned.opened.clock, presenting)
        } else {
            let capture = read_capture(path)?;
            let presenting = soak::Presenting::of(&capture.records);
            (capture.clock, presenting)
        };
    let Some(span) = presenting.span(&source) else {
        return Err(Stopped::usage(format!(
            "{source} holds no commit of an animation. --animation names the capture `dsido \
             screen animate --out` writes"
        )));
    };
    Ok(AnimationRead {
        source,
        clock,
        span,
    })
}

impl AnimationRead {
    /// The span, once the capture it is applied to is known to be on the
    /// animation's clock: Nothing is set against a time of another machine
    /// or boot.
    fn span_for(
        &self,
        source: &str,
        clock: &crate::timing::ClockIdentity,
    ) -> Result<soak::Span, Stopped> {
        timing_report::shared_clock_of(&[(self.source.as_str(), &self.clock), (source, clock)])?;
        Ok(self.span.clone())
    }
}

/// The span `--from` and `--until` name, for a capture whose window began at
/// `start_ns`. Nothing when neither was given.
fn offsets_span(args: &TimingArgs, start_ns: u64) -> Option<soak::Span> {
    let at = |offset: Option<Duration>| {
        offset.map(|offset| {
            start_ns.saturating_add(u64::try_from(offset.as_nanos()).unwrap_or(u64::MAX))
        })
    };
    let basis = match (args.from, args.until) {
        (None, None) => return None,
        (Some(_), None) => "given with --from",
        (None, Some(_)) => "given with --until",
        (Some(_), Some(_)) => "given with --from and --until",
    };
    Some(soak::Span {
        from_ns: at(args.from),
        until_ns: at(args.until),
        basis: basis.to_owned(),
    })
}

/// The one span of a series: The animation's, the offsets', or what both
/// allow.
fn series_span(
    args: &TimingArgs,
    animation: Option<soak::Span>,
    start_ns: u64,
) -> Option<soak::Span> {
    match (animation, offsets_span(args, start_ns)) {
        (Some(animation), Some(offsets)) => Some(animation.narrowed_by(&offsets)),
        (one, other) => one.or(other),
    }
}

/// What a series was asked for, beyond the capture it is of.
struct SeriesAsked<'a> {
    args: &'a TimingArgs,
    figure: &'static soak::Figure,
    bucket_ns: u64,
    thresholds: &'a [u64],
    animation: Option<&'a AnimationRead>,
}

/// One figure of a stream, read in one pass. The window's start is in the
/// first line, and the buckets count from it. The clocks are held to each
/// other at the first record, before any length is counted.
fn series_of_stream(
    path: &Path,
    source: &str,
    asked: &SeriesAsked<'_>,
) -> Result<soak::SeriesReport, Stopped> {
    // What the stream's watch says of the session is read in a pass of its
    // own, before the figure is followed: A length is set against a span
    // that may end after it, and the two are written by two tasks. This
    // pass keeps the session's records only.
    let mut following = session_state::Following::default();
    let watched =
        capture_stream::scan_file(path, |_, index, record| following.feed(index, &record))?;
    let session = following.seen(watched.opened.started.value_ns);
    let begin = |opened: &capture_stream::Opened| -> Result<soak::Gathering, Stopped> {
        let presenting = asked
            .animation
            .map(|animation| animation.span_for(source, &opened.clock))
            .transpose()?;
        let start_ns = opened.started.value_ns;
        Ok(soak::Gathering::of(asked.figure, start_ns, asked.bucket_ns)
            .within(series_span(asked.args, presenting, start_ns))
            .beside_session(session.clone(), asked.args.exclude_locked))
    };
    let mut gathering: Option<soak::Gathering> = None;
    let mut refused: Option<Stopped> = None;
    let scanned = capture_stream::scan_file(path, |opened, index, record| {
        if refused.is_some() {
            return;
        }
        if gathering.is_none() {
            match begin(opened) {
                Ok(following) => gathering = Some(following),
                Err(stopped) => {
                    refused = Some(stopped);
                    return;
                }
            }
        }
        if let Some(gathering) = &mut gathering {
            gathering.feed(index, &record);
        }
    })?;
    if let Some(stopped) = refused {
        return Err(stopped);
    }
    let header = scanned.header();
    let gathering = match gathering {
        Some(gathering) => gathering,
        // A stream with no record still has its header to hold the
        // animation's clock to.
        None => begin(&scanned.opened)?,
    };
    Ok(gathering.report(source, &header, asked.thresholds))
}

/// `timing --series`: One figure of one capture over time. A capture that
/// is a stream is read one record at a time and never held whole; one that
/// is a document is read as every command reads it.
fn run_series(args: &TimingArgs, name: &str, json: bool) -> Result<Verdict, Stopped> {
    let [path] = &args.captures[..] else {
        return Err(Stopped::usage(
            "--series follows a figure through one capture: Name one capture file. The capture \
             of an animation that ran beside it is named with --animation"
                .to_owned(),
        ));
    };
    let Some(figure) = soak::figure(name) else {
        return Err(Stopped::usage(format!(
            "`{name}` is not a figure that can be followed over time. The figures are: {}",
            soak::FIGURES
                .iter()
                .map(|figure| figure.name)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    let bucket_ns = u64::try_from(args.bucket.as_nanos()).unwrap_or(u64::MAX);
    if bucket_ns == 0 {
        return Err(Stopped::usage("--bucket 0 is no length of time".to_owned()));
    }
    if let (Some(from), Some(until)) = (args.from, args.until)
        && from >= until
    {
        return Err(Stopped::usage(
            "--from is not before --until, so no length could lie between them".to_owned(),
        ));
    }
    let thresholds: Vec<u64> = args
        .over
        .iter()
        .map(|over| u64::try_from(over.as_nanos()).unwrap_or(u64::MAX))
        .collect();
    let animation = args.animation.as_deref().map(read_animation).transpose()?;
    let source = source_name(path);
    let report =
        if path.as_os_str() != capture::STANDARD_INPUT && capture_stream::file_is_stream(path) {
            let asked = SeriesAsked {
                args,
                figure,
                bucket_ns,
                thresholds: &thresholds,
                animation: animation.as_ref(),
            };
            series_of_stream(path, &source, &asked)?
        } else {
            let capture = read_capture(path)?;
            let presenting = animation
                .as_ref()
                .map(|animation| animation.span_for(&source, &capture.clock))
                .transpose()?;
            let span = series_span(args, presenting, capture.window.start.value_ns);
            let report = soak::series(
                &source,
                &capture,
                figure,
                bucket_ns,
                &thresholds,
                soak::Counted {
                    span: span.as_ref(),
                    exclude_session_away: args.exclude_locked,
                },
            );
            if report.whole.is_none() && !json {
                let held = soak::figures_held(&capture.records);
                eprintln!(
                    "The figures this capture holds a length of: {}",
                    if held.is_empty() {
                        "none".to_owned()
                    } else {
                        held.join(", ")
                    }
                );
            }
            report
        };
    if json {
        print_document(&report)?;
    } else if args.markdown {
        print!("{}", soak::to_markdown(&report));
    } else {
        println!("=== Timing over the run ===");
        print!("{}", soak::to_text(&report));
    }
    Ok(Verdict::Clear)
}

fn run_timing(args: &TimingArgs, json: bool) -> Result<Verdict, Stopped> {
    if let Some(figure) = &args.series {
        return run_series(args, figure, json);
    }
    if args.from.is_some()
        || args.until.is_some()
        || args.animation.is_some()
        || args.exclude_locked
    {
        return Err(Stopped::usage(
            "--from, --until, --animation and --exclude-locked go with --series: They say which \
             lengths of the one figure are counted"
                .to_owned(),
        ));
    }
    let captures = read_captures(&args.captures)?;
    let timing = timing_report::report(&captures)?;
    if json {
        print_document(&timing)?;
    } else {
        println!("=== Timing ===");
        print!("{}", timing_report::to_text(&timing));
    }
    Ok(Verdict::Clear)
}

/// The two captures of a closed loop, and what pairing them gave.
#[derive(Serialize)]
struct LoopDocument<'a> {
    /// The two files, under names the report's own members do not use.
    injection_capture: &'a str,
    witness_capture: &'a str,
    /// The machine and boot both captures name.
    clock: &'a crate::timing::ClockIdentity,
    /// Whether every step a window can see was seen by the witness.
    closed: bool,
    #[serde(flatten)]
    report: &'a closed_loop::LoopReport,
}

fn run_loop(args: &LoopArgs, json: bool) -> Result<Verdict, Stopped> {
    let captures = read_captures(&[args.injection.clone(), args.witness.clone()])?;
    let (injected, witnessed) = (&captures[0], &captures[1]);
    if !injected.1.records.iter().any(injection::is_injection) {
        return Err(Stopped::usage(format!(
            "{} holds no injection. The first capture is the one `dsido <route> inject --out` \
             writes",
            injected.0
        )));
    }
    if !witnessed
        .1
        .records
        .iter()
        .any(|record| record.mechanism_id == closed_loop::WITNESS)
    {
        return Err(Stopped::usage(format!(
            "{} holds no witness records. The second capture is the one `dsisee input witness \
             --out` writes",
            witnessed.0
        )));
    }
    // Nothing is paired across two clocks.
    let clock = timing_report::shared_clock(&captures)?;
    // An event that came after the injection's capture ended is of later
    // input, and is paired with no step of it.
    let ended = &injected.1.window.end;
    let report = closed_loop::pair_within(
        &injected.1.records,
        &witnessed.1.records,
        &witnessed.1.clock,
        (ended.clock == crate::timing::ClockSource::InstrumentArrival).then_some(ended.value_ns),
    );
    let closed = report.closed();
    if json {
        print_document(&LoopDocument {
            injection_capture: &injected.0,
            witness_capture: &witnessed.0,
            clock: &clock,
            closed,
            report: &report,
        })?;
    } else {
        println!("=== Closed loop ===");
        println!("Injection: {}", injected.0);
        println!("Witness:   {}", witnessed.0);
        println!("Both name one machine and one boot, so their times are on one clock.\n");
        print!("{}", closed_loop::to_text(&report));
    }
    Ok(if closed {
        Verdict::Clear
    } else {
        Verdict::Failing
    })
}

/// The captures of an input-to-pixels measurement, and what pairing them
/// gave.
#[derive(Serialize)]
struct GlassDocument<'a> {
    /// The files, under names the report's own members do not use: The
    /// capture of the window that drew the markers, the injection when there
    /// is one, and the capture whose buffers were read.
    marked_capture: &'a str,
    injection_capture: Option<&'a str>,
    read_capture: &'a str,
    /// The machine and boot every capture names.
    clock: &'a crate::timing::ClockIdentity,
    /// Whether every frame that was to be captured was.
    closed: bool,
    /// What the captures' watch of the session says of the pairing. Absent
    /// when neither capture holds a watch.
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<&'a glass::SessionDuring>,
    #[serde(flatten)]
    report: &'a glass::GlassReport,
}

/// The one capture route whose marker reads a capture holds. A capture with
/// none was taken without `--read-markers`, and one with several is not one
/// measurement.
fn route_read(source: &str, capture: &Capture) -> Result<String, Stopped> {
    let mut routes = glass::routes_read(&capture.records);
    match routes.len() {
        0 => Err(Stopped::usage(format!(
            "{source} holds no marker reading. The last capture is the one `dsisee capture \
             probe --read-markers --out` or `dsisee capture observe --read-markers --out` writes"
        ))),
        1 => Ok(routes.remove(0)),
        _ => Err(Stopped::usage(format!(
            "{source} holds marker readings of {} capture routes ({}). Give a capture taken \
             through one route",
            routes.len(),
            routes.join(", ")
        ))),
    }
}

fn run_glass(args: &GlassArgs, json: bool) -> Result<Verdict, Stopped> {
    let captures = read_captures(&args.captures)?;
    let (marked, read) = (&captures[captures.len() - 2], &captures[captures.len() - 1]);
    let injected = (captures.len() == 3).then(|| &captures[0]);
    let report = if let Some(injected) = injected {
        if !injected.1.records.iter().any(injection::is_injection) {
            return Err(Stopped::usage(format!(
                "{} holds no injection. Of three captures the first is the one `dsido <route> \
                 inject --out` writes",
                injected.0
            )));
        }
        if !glass::holds_marked_frames(&marked.1.records, closed_loop::WITNESS) {
            return Err(Stopped::usage(format!(
                "{} holds no frame of a witness with a marker. Of three captures the second is \
                 the one `dsisee input witness --markers --out` writes",
                marked.0
            )));
        }
        let route = route_read(&read.0, &read.1)?;
        // Nothing is paired across two clocks.
        timing_report::shared_clock(&captures)?;
        glass::pair_input(
            &injected.1.records,
            glass::Taken::of(&marked.1),
            glass::Taken::of(&read.1),
            &route,
        )
    } else {
        if !glass::holds_marked_frames(&marked.1.records, glass::ANIMATION) {
            return Err(Stopped::usage(format!(
                "{} holds no frame of an animation. Of two captures the first is the one `dsido \
                 screen animate --out` writes; for an injection and a witness, give three",
                marked.0
            )));
        }
        let route = route_read(&read.0, &read.1)?;
        timing_report::shared_clock(&captures)?;
        glass::pair_animation(
            glass::Taken::of(&marked.1),
            glass::Taken::of(&read.1),
            &route,
        )
    };
    let clock = timing_report::shared_clock(&captures)?;
    let closed = report.closed();
    let session = glass::session_during(
        (&marked.0, &marked.1),
        (&read.0, &read.1),
        &report.capture_route,
    );
    if json {
        print_document(&GlassDocument {
            session: session.as_ref(),
            marked_capture: &marked.0,
            injection_capture: injected.map(|(source, _)| source.as_str()),
            read_capture: &read.0,
            clock: &clock,
            closed,
            report: &report,
        })?;
    } else {
        println!("=== Input to pixels ===");
        if let Some((source, _)) = injected {
            println!("Injection: {source}");
            println!("Witness:   {}", marked.0);
        } else {
            println!("Animation: {}", marked.0);
        }
        println!("Capture:   {}", read.0);
        println!("All name one machine and one boot, so their times are on one clock.\n");
        print!("{}", glass::to_text(&report));
        if let Some(session) = &session {
            print!("{}", glass::session_text(session));
        }
    }
    Ok(if closed {
        Verdict::Clear
    } else {
        Verdict::Failing
    })
}

/// The two captures of a clipboard loop, and what pairing them gave.
#[derive(Serialize)]
struct ClipboardDocument<'a> {
    set_capture: &'a str,
    watch_capture: &'a str,
    /// The machine and boot both captures name.
    clock: &'a crate::timing::ClockIdentity,
    /// Whether the content that was set came back whole to the watcher.
    closed: bool,
    #[serde(flatten)]
    report: &'a clipboard::ClipboardLoop,
}

fn run_clipboard(args: &ClipboardArgs, json: bool) -> Result<Verdict, Stopped> {
    let captures = read_captures(&[args.set.clone(), args.watch.clone()])?;
    let (set, watch) = (&captures[0], &captures[1]);
    if !set.1.records.iter().any(clipboard::is_set) {
        return Err(Stopped::usage(format!(
            "{} holds no clipboard set. The first capture is the one `dsido clipboard set \
             --out` writes",
            set.0
        )));
    }
    if !watch
        .1
        .records
        .iter()
        .any(|record| clipboard::WATCHERS.contains(&record.mechanism_id.as_ref()))
    {
        return Err(Stopped::usage(format!(
            "{} holds no clipboard watcher records. The second capture is the one `dsisee \
             clipboard observe --read --out` writes",
            watch.0
        )));
    }
    // Nothing is paired across two clocks.
    let clock = timing_report::shared_clock(&captures)?;
    let report = clipboard::pair(&set.1.records, &watch.1.records);
    let closed = report.closed();
    if json {
        print_document(&ClipboardDocument {
            set_capture: &set.0,
            watch_capture: &watch.0,
            clock: &clock,
            closed,
            report: &report,
        })?;
    } else {
        println!("=== Clipboard loop ===");
        println!("Set:   {}", set.0);
        println!("Watch: {}", watch.0);
        println!("Both name one machine and one boot, so their times are on one clock.\n");
        print!("{}", clipboard::loop_text(&report));
    }
    Ok(if closed {
        Verdict::Clear
    } else {
        Verdict::Failing
    })
}

/// The two captures of an audio loop, and what pairing them gave.
#[derive(Serialize)]
struct AudioDocument<'a> {
    play_capture: &'a str,
    stream_capture: &'a str,
    /// The machine and boot both captures name.
    clock: &'a crate::timing::ClockIdentity,
    /// Whether every marker played was heard on the monitor.
    closed: bool,
    #[serde(flatten)]
    report: &'a audio_loop::AudioLoop,
}

fn run_audio(args: &AudioArgs, json: bool) -> Result<Verdict, Stopped> {
    let captures = read_captures(&[args.play.clone(), args.stream.clone()])?;
    let (play, stream) = (&captures[0], &captures[1]);
    if !play.1.records.iter().any(audio_loop::is_play) {
        return Err(Stopped::usage(format!(
            "{} holds no audio play. The first capture is the one `dsido audio play --out` \
             writes",
            play.0
        )));
    }
    if !stream.1.records.iter().any(audio_loop::is_monitor) {
        return Err(Stopped::usage(format!(
            "{} holds no audio stream records. The second capture is the one `dsisee audio \
             stream --out` writes",
            stream.0
        )));
    }
    // Nothing is paired across two clocks.
    let clock = timing_report::shared_clock(&captures)?;
    let report = audio_loop::pair(&play.1.records, &stream.1.records);
    let closed = report.closed();
    if json {
        print_document(&AudioDocument {
            play_capture: &play.0,
            stream_capture: &stream.0,
            clock: &clock,
            closed,
            report: &report,
        })?;
    } else {
        println!("=== Audio loop ===");
        println!("Play:   {}", play.0);
        println!("Stream: {}", stream.0);
        println!("Both name one machine and one boot, so their times are on one clock.\n");
        print!("{}", audio_loop::loop_text(&report));
    }
    Ok(if closed {
        Verdict::Clear
    } else {
        Verdict::Failing
    })
}

// ── compare ─────────────────────────────────────────────────────────────────

/// The classes a command line asked to fail on, without repeats.
fn classes_asked(fail_on: &[String]) -> Vec<RegressionClass> {
    if fail_on.iter().any(|class| class == EVERY_CLASS) {
        return RegressionClass::ALL.to_vec();
    }
    let mut asked: Vec<RegressionClass> = fail_on
        .iter()
        .filter_map(|class| RegressionClass::of_key(class))
        .collect();
    asked.sort_unstable();
    asked.dedup();
    asked
}

/// The `JUnit` report of a comparison: One test case per class. A class that
/// was not asked for, or that the two captures gave nothing to compare, is
/// skipped and never passed.
fn junit_of_comparison(comparison: &Comparison, asked: &[RegressionClass]) -> JunitReport {
    let mut junit = JunitReport::new("dsitell compare");
    for class in RegressionClass::ALL {
        let found: Vec<&str> = comparison
            .regressions_of(class)
            .into_iter()
            .map(|regression| regression.what.as_str())
            .collect();
        let listed = found.join("; ");
        if !comparison.compared_anything(class) {
            junit.add_skipped(
                class.key(),
                "the two captures gave this class nothing to compare".to_owned(),
            );
        } else if !asked.contains(&class) {
            junit.add_skipped(
                class.key(),
                format!(
                    "not named with --fail-on; {} regression(s) found{}{listed}",
                    found.len(),
                    if found.is_empty() { "" } else { ": " }
                ),
            );
        } else if found.is_empty() {
            junit.add(class.key(), Duration::ZERO, None);
        } else {
            junit.add(class.key(), Duration::ZERO, Some(listed));
        }
    }
    junit
}

#[derive(Serialize)]
struct CompareDocument<'a> {
    /// The classes named with --fail-on.
    fail_on: Vec<&'static str>,
    /// Whether a class named with --fail-on has a regression.
    failing: bool,
    #[serde(flatten)]
    comparison: &'a Comparison,
}

fn run_compare(args: &CompareArgs, json: bool) -> Result<Verdict, Stopped> {
    if !(args.timing_threshold.is_finite() && args.timing_threshold >= 0.0) {
        return Err(Stopped::usage(format!(
            "--timing-threshold {} is not a percentage: It has to be 0 or more",
            args.timing_threshold
        )));
    }
    let captures = read_captures(&[args.baseline.clone(), args.candidate.clone()])?;
    let comparison = compare::compare(
        &captures[0],
        &captures[1],
        TimingPolicy {
            threshold_percent: args.timing_threshold,
            min_count: args.timing_min_count,
        },
    );
    let asked = classes_asked(&args.fail_on);
    let failing = comparison
        .regressions
        .iter()
        .any(|regression| asked.contains(&regression.class));

    if let Some(path) = &args.junit {
        std::fs::write(path, junit_of_comparison(&comparison, &asked).to_xml()).map_err(|e| {
            Stopped {
                kind: "output",
                message: format!("writing the JUnit report to '{}': {e}", path.display()),
            }
        })?;
        if !json {
            eprintln!("junit report: {}", path.display());
        }
    }

    if json {
        print_document(&CompareDocument {
            fail_on: asked.iter().map(|class| class.key()).collect(),
            failing,
            comparison: &comparison,
        })?;
    } else {
        println!("=== Comparison of two captures ===");
        println!("This is a reading of two captures. Nothing on this machine was looked at.\n");
        print!("{}", compare::to_text(&comparison));
        if asked.is_empty() {
            println!("No class was named with --fail-on, so the exit code is 0 whatever differs.");
        } else {
            let named: Vec<&str> = asked.iter().map(|class| class.key()).collect();
            println!(
                "Failing on: {}. {}",
                named.join(", "),
                if failing {
                    "A regression of a named class was found."
                } else {
                    "No regression of a named class was found."
                }
            );
        }
    }
    Ok(if failing {
        Verdict::Failing
    } else {
        Verdict::Clear
    })
}

// ── matrix ──────────────────────────────────────────────────────────────────

fn run_matrix(args: &MatrixArgs, json: bool) -> Result<Verdict, Stopped> {
    let captures = read_captures(&args.captures)?;
    let matrix = matrix::matrix(&captures, args.all_timings);
    if json {
        print_document(&matrix)?;
    } else if args.markdown {
        print!("{}", matrix::to_markdown(&matrix));
    } else {
        println!("=== Matrix of {} capture(s) ===", captures.len());
        println!("This is a reading of captures. Nothing on this machine was looked at.\n");
        print!("{}", matrix::to_text(&matrix));
    }
    Ok(Verdict::Clear)
}

// ── replay ──────────────────────────────────────────────────────────────────

/// Read one capture with whatever reading an earlier command stored in the
/// same file.
fn read_with_stored(
    path: &Path,
) -> Result<((String, Capture), Option<serde_json::Value>), Stopped> {
    if path.as_os_str() == capture::STANDARD_INPUT && std::io::stdin().is_terminal() {
        return Err(Stopped::usage(
            "no capture was given. Name a capture file, or pipe one in on standard input"
                .to_owned(),
        ));
    }
    let (source, text) = capture::read_text(path)?;
    let capture = capture::parse(&text, &source)?;
    // The text parsed as a capture, so it is JSON; a second failure here
    // would only mean no stored reading is looked for.
    let stored = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|document| document.get("health").cloned());
    Ok(((source, capture), stored))
}

#[derive(Serialize)]
struct ReplayDocument<'a> {
    captures: &'a [replay::Replay],
}

/// What `--out` adds to the capture: This build's reading, and which build.
#[derive(Serialize)]
struct ReplayMember<'a> {
    read_by_version: &'a str,
    health: &'a HealthSummary,
    timing: &'a TimingReport,
}

#[derive(Serialize)]
struct Replayed<'a> {
    #[serde(flatten)]
    capture: &'a Capture,
    replay: ReplayMember<'a>,
}

fn run_replay(args: &ReplayArgs, json: bool) -> Result<Verdict, Stopped> {
    let standard_input = [PathBuf::from(capture::STANDARD_INPUT)];
    let paths = if args.captures.is_empty() {
        &standard_input[..]
    } else {
        &args.captures[..]
    };
    if args.out.is_some() && paths.len() != 1 {
        return Err(Stopped::usage(format!(
            "--out writes one capture, and {} were given",
            paths.len()
        )));
    }
    let read: Vec<((String, Capture), Option<serde_json::Value>)> = paths
        .iter()
        .map(|path| read_with_stored(path))
        .collect::<Result<_, _>>()?;
    let replays: Vec<replay::Replay> = read
        .iter()
        .map(|(named, stored)| replay::replay(named, stored.as_ref()))
        .collect();

    if let (Some(path), Some(((_, capture), _)), Some(replayed)) =
        (&args.out, read.first(), replays.first())
    {
        let text = serde_json::to_string_pretty(&Replayed {
            capture,
            replay: ReplayMember {
                read_by_version: replayed.read_by_version,
                health: &replayed.health,
                timing: &replayed.timing,
            },
        })
        .map_err(|e| Stopped::output(&e.into()))?;
        capture::create_private(path)
            .and_then(|mut file| {
                use std::io::Write as _;
                writeln!(file, "{text}")
            })
            .map_err(|e| Stopped {
                kind: "output",
                message: format!("writing the capture to '{}': {e}", path.display()),
            })?;
        if !json {
            eprintln!("capture with this build's reading: {}", path.display());
        }
    }

    if json {
        print_document(&ReplayDocument { captures: &replays })?;
    } else {
        for replayed in &replays {
            println!("=== Replay of the capture {} ===", replayed.source);
            println!("This is a reading of the capture. Nothing on this machine was looked at.");
            println!("{}", replay::to_text(replayed));
        }
    }
    Ok(Verdict::Clear)
}

// ── bundle and scrub ────────────────────────────────────────────────────────

/// A bundle: the redacted capture, with what was redacted and the health
/// summary of the redacted capture beside it.
#[derive(Serialize)]
struct Bundle<'a> {
    #[serde(flatten)]
    capture: &'a Capture,
    redaction: &'a RedactionReport,
    health: &'a HealthSummary,
}

/// What `bundle` prints in JSON mode. The bundle itself is in the file.
#[derive(Serialize)]
struct BundleWritten<'a> {
    bundle: String,
    source: &'a str,
    records: usize,
    redaction: &'a RedactionReport,
}

fn run_bundle(args: &BundleArgs, json: bool) -> Result<Verdict, Stopped> {
    let source = source_name(&args.capture);
    let capture = read_capture(&args.capture)?;
    let asked = bundle::Asked {
        app_ids: args.redact_app_ids,
    };
    let (redacted, redaction) = bundle::redact(&capture, asked);
    // The summary is read from the redacted capture, so that what it quotes
    // is already placeholders.
    let health = health::interpret(&redacted);

    let text = serde_json::to_string_pretty(&Bundle {
        capture: &redacted,
        redaction: &redaction,
        health: &health,
    })
    .map_err(|e| Stopped::output(&e.into()))?;
    std::fs::write(&args.out, format!("{text}\n")).map_err(|e| Stopped {
        kind: "output",
        message: format!("writing the bundle to '{}': {e}", args.out.display()),
    })?;

    if json {
        print_document(&BundleWritten {
            bundle: args.out.display().to_string(),
            source: &source,
            records: redacted.records.len(),
            redaction: &redaction,
        })?;
    } else {
        println!(
            "Bundle of {source} written to {} ({} records).",
            args.out.display(),
            redacted.records.len()
        );
        print!("{}", bundle::to_text(&redaction));
    }
    Ok(Verdict::Clear)
}

/// The file a publishable set's manifest is written to.
const MANIFEST: &str = "MANIFEST.json";

/// One redacted capture of a set. It is a bundle whose redaction counts are
/// the whole set's, which the copy says of itself.
#[derive(Serialize)]
struct SetMember<'a> {
    #[serde(flatten)]
    capture: &'a Capture,
    redaction: &'a RedactionReport,
    redaction_covers: &'static str,
    health: &'a HealthSummary,
}

const COVERS_THE_SET: &str = "the whole set this capture was redacted with; see MANIFEST.json";

/// One file of a publishable set, as its manifest lists it.
#[derive(Debug, Serialize)]
struct ManifestFile {
    file: String,
    bytes: usize,
    sha256: String,
    records: usize,
    tool: String,
    tool_version: String,
}

/// The manifest of a publishable set.
#[derive(Serialize)]
struct Manifest<'a> {
    made_by: &'static str,
    made_by_version: &'static str,
    /// How each file's digest was computed.
    digest: &'static str,
    files: &'a [ManifestFile],
    /// Files of the source directory that were not taken. Their names are
    /// not listed: A name can hold what the redaction is for.
    files_not_taken: usize,
    redaction: &'a RedactionReport,
}

/// A file of the directory that is not part of the set, and why.
#[derive(Debug, Serialize)]
struct NotTaken {
    file: String,
    reason: String,
}

/// What `scrub` prints in JSON mode. The set itself is in the directory.
#[derive(Serialize)]
struct ScrubWritten<'a> {
    source: String,
    out: String,
    manifest: String,
    manifest_sha256: String,
    files: &'a [ManifestFile],
    not_taken: &'a [NotTaken],
    redaction: &'a RedactionReport,
}

/// What a directory holds: Its captures, each under the name its copy is
/// written to, and the files that are none.
struct Directory {
    captures: Vec<(String, Capture)>,
    not_taken: Vec<NotTaken>,
}

/// The extensions of the files `scrub` reads: A capture as one document,
/// and a long run's capture as lines.
const CAPTURE_EXTENSIONS: [&str; 2] = ["json", "jsonl"];

/// The name a capture's copy is written under. A copy is always one
/// document, so a stream's copy is not named as lines of JSON.
fn written_as(path: &Path, name: &str) -> String {
    if path
        .extension()
        .is_some_and(|extension| extension == "jsonl")
    {
        return Path::new(name)
            .with_extension("json")
            .to_string_lossy()
            .into_owned();
    }
    name.to_owned()
}

fn captures_of(directory: &Path) -> Result<Directory, Stopped> {
    let entries = std::fs::read_dir(directory).map_err(|e| Stopped {
        kind: "unreadable",
        message: format!(
            "{}: cannot be read as a directory: {e}",
            directory.display()
        ),
    })?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    let (mut taken, mut not_taken) = (Vec::new(), Vec::new());
    for path in paths {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let reason = if path.is_dir() {
            "a directory, and subdirectories are not entered".to_owned()
        } else if !CAPTURE_EXTENSIONS.iter().any(|known| {
            path.extension()
                .is_some_and(|extension| extension == *known)
        }) {
            "not a .json or .jsonl file".to_owned()
        } else {
            // Whether a file is one document or a stream is read from its
            // content and never from its name.
            match capture::read(&path) {
                Ok(capture) => {
                    taken.push((written_as(&path, &name), capture));
                    continue;
                }
                Err(ReadFault::Absent { .. }) => "no longer there".to_owned(),
                Err(ReadFault::Unreadable { reason, .. }) => format!("cannot be read: {reason}"),
                Err(ReadFault::Empty { .. }) => "empty, so it holds no capture".to_owned(),
                Err(ReadFault::CutOff { reason, .. }) => format!(
                    "not a whole capture: Its JSON ends before the document does ({reason})"
                ),
                Err(ReadFault::NotACapture { reason, .. }) => format!("not a capture: {reason}"),
                Err(ReadFault::UnknownSchema { found, .. }) => format!(
                    "a capture with schema version \"{found}\", which this build does not read"
                ),
            }
        };
        not_taken.push(NotTaken { file: name, reason });
    }
    Ok(Directory {
        captures: taken,
        not_taken,
    })
}

/// Why a set cannot be written where it was asked to go, when it cannot.
fn refuse_destination(args: &ScrubArgs, names: &[&str]) -> Option<String> {
    let same_directory = match (args.directory.canonicalize(), args.out.canonicalize()) {
        (Ok(from), Ok(to)) => from == to,
        _ => false,
    };
    if same_directory {
        return Some(format!(
            "--out names the directory the captures are in ({}). The redacted copies go to \
             another directory, so that no capture is overwritten by its copy",
            args.out.display()
        ));
    }
    let mut seen: Vec<&str> = Vec::new();
    for name in names.iter().copied().chain([MANIFEST]) {
        if seen.contains(&name) {
            return Some(format!(
                "two files of the set would be written as '{name}'. Rename one of the captures"
            ));
        }
        seen.push(name);
        if args.out.join(name).exists() {
            return Some(format!(
                "'{}' is already there, and nothing is overwritten. Name an empty directory",
                args.out.join(name).display()
            ));
        }
    }
    None
}

/// A publishable set, ready to be written: Each file's text, the manifest
/// that lists them, and what was replaced.
struct PublishableSet {
    files: Vec<ManifestFile>,
    /// The text of each file, in the order of `files`.
    texts: Vec<String>,
    manifest: String,
    report: RedactionReport,
}

/// Redact captures as one set and write out, in memory, what the set is made
/// of. Nothing is written to disk here.
fn publishable_set(
    taken: &[(String, Capture)],
    files_not_taken: usize,
    asked: bundle::Asked,
) -> Result<PublishableSet, Stopped> {
    let set = bundle::redact_set(taken, asked);
    let (mut files, mut texts) = (Vec::new(), Vec::new());
    for (name, redacted) in &set.captures {
        // The summary is read from the redacted capture, so that what it
        // quotes is already placeholders.
        let health = health::interpret(redacted);
        let mut text = serde_json::to_string_pretty(&SetMember {
            capture: redacted,
            redaction: &set.report,
            redaction_covers: COVERS_THE_SET,
            health: &health,
        })
        .map_err(|e| Stopped::output(&e.into()))?;
        text.push('\n');
        files.push(ManifestFile {
            file: name.clone(),
            bytes: text.len(),
            sha256: fingerprint::sha256_hex(text.as_bytes()),
            records: redacted.records.len(),
            tool: redacted.tool.clone(),
            tool_version: redacted.tool_version.clone(),
        });
        texts.push(text);
    }
    let mut manifest = report::versioned_json(&Manifest {
        made_by: BIN,
        made_by_version: env!("CARGO_PKG_VERSION"),
        digest: "SHA-256 of the file's bytes, in hexadecimal",
        files: &files,
        files_not_taken,
        redaction: &set.report,
    })
    .map_err(|e| Stopped::output(&e))?;
    manifest.push('\n');
    Ok(PublishableSet {
        files,
        texts,
        manifest,
        report: set.report,
    })
}

fn run_scrub(args: &ScrubArgs, json: bool) -> Result<Verdict, Stopped> {
    let Directory {
        captures: taken,
        not_taken,
    } = captures_of(&args.directory)?;
    if taken.is_empty() {
        return Err(Stopped::usage(format!(
            "{} holds no capture: None of its .json or .jsonl files is one",
            args.directory.display()
        )));
    }
    let asked = bundle::Asked {
        app_ids: args.redact_app_ids,
    };
    let set = publishable_set(&taken, not_taken.len(), asked)?;
    let names: Vec<&str> = set.files.iter().map(|file| file.file.as_str()).collect();
    if let Some(why) = refuse_destination(args, &names) {
        return Err(Stopped::usage(why));
    }
    std::fs::create_dir_all(&args.out).map_err(|e| Stopped {
        kind: "output",
        message: format!("creating the directory '{}': {e}", args.out.display()),
    })?;
    let texts = set.texts.iter().map(String::as_str);
    for (name, text) in names
        .iter()
        .copied()
        .zip(texts)
        .chain([(MANIFEST, set.manifest.as_str())])
    {
        std::fs::write(args.out.join(name), text).map_err(|e| Stopped {
            kind: "output",
            message: format!("writing '{}': {e}", args.out.join(name).display()),
        })?;
    }
    let (files, manifest) = (&set.files, &set.manifest);

    if json {
        print_document(&ScrubWritten {
            source: args.directory.display().to_string(),
            out: args.out.display().to_string(),
            manifest: args.out.join(MANIFEST).display().to_string(),
            manifest_sha256: fingerprint::sha256_hex(manifest.as_bytes()),
            files,
            not_taken: &not_taken,
            redaction: &set.report,
        })?;
    } else {
        println!(
            "{} capture(s) of {} written to {}, redacted as one set.",
            files.len(),
            args.directory.display(),
            args.out.display()
        );
        for file in files {
            println!("  {}  {}  {} bytes", file.sha256, file.file, file.bytes);
        }
        println!(
            "  {}  {MANIFEST}",
            fingerprint::sha256_hex(manifest.as_bytes())
        );
        if !not_taken.is_empty() {
            println!("Not taken:");
            for file in &not_taken {
                println!("  {}: {}", file.file, file.reason);
            }
        }
        print!("{}", bundle::to_text(&set.report));
    }
    Ok(Verdict::Clear)
}

#[derive(Serialize)]
struct Catalog<'a> {
    findings: Vec<&'a FindingKind>,
}

fn print_finding(kind: &FindingKind) {
    println!("{}  {}  {}", kind.id, kind.severity.label(), kind.title);
    println!("  Raised when: {}", kind.raised_when);
    println!("  {}", kind.explanation);
    if let Some(action) = kind.action {
        println!("  What to do: {action}");
    }
}

fn run_findings(args: &FindingsArgs, json: bool) -> Result<Verdict, Stopped> {
    if args.markdown {
        print!("{}", findings::reference_document());
        return Ok(Verdict::Clear);
    }
    let listed: Vec<&FindingKind> = match &args.id {
        None => findings::CATALOG.iter().collect(),
        Some(id) => vec![findings::kind(id).ok_or_else(|| {
            Stopped::usage(format!(
                "no finding is called '{id}'. Run `dsitell findings` for the catalog."
            ))
        })?],
    };
    if json {
        print_document(&Catalog { findings: listed })?;
    } else if args.id.is_some() {
        for kind in &listed {
            print_finding(kind);
        }
    } else {
        for kind in &listed {
            println!(
                "{:<11} {:<8} {}",
                kind.id,
                kind.severity.label(),
                kind.title
            );
        }
        println!("\nRun `dsitell findings <id>` for one in full.");
    }
    Ok(Verdict::Clear)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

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
            // Reading a file asks nobody, needs no privilege and changes nothing.
            assert!(
                !doc.permission_dialog && !doc.needs_privilege && !doc.side_effects,
                "{}",
                doc.name
            );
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
        crate::manual::assert_as_stored("dsitell", &Cli::command());
    }

    #[test]
    fn the_command_line_parses() {
        Cli::command().debug_assert();
        assert!(Cli::try_parse_from(["dsitell", "health", "a.json", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "health"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "health", "a.json", "b.json"]).is_ok());
        assert!(
            Cli::try_parse_from(["dsitell", "health", "--fail-on-absent", "--junit", "x.xml"])
                .is_ok()
        );
        assert!(Cli::try_parse_from(["dsitell", "timing", "a.json", "b.json"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "bundle", "a.json", "--out", "b.json"]).is_ok());
        // A bundle with nowhere to go is a usage error.
        assert!(Cli::try_parse_from(["dsitell", "bundle", "a.json"]).is_err());
        assert!(Cli::try_parse_from(["dsitell", "findings", "PORTAL-001"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "help", "health"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "clipboard", "set.json", "watch.json"]).is_ok());
        // The clipboard loop is two captures, as the input loop is.
        assert!(Cli::try_parse_from(["dsitell", "clipboard", "set.json"]).is_err());
        assert!(Cli::try_parse_from(["dsitell", "audio", "play.json", "stream.json"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "audio", "play.json"]).is_err());
        // Input to pixels is two captures or three, and never one or four.
        assert!(Cli::try_parse_from(["dsitell", "glass", "a.json", "c.json"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "glass", "i.json", "w.json", "c.json"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "glass", "a.json"]).is_err());
        assert!(Cli::try_parse_from(["dsitell", "glass", "a", "b", "c", "d"]).is_err());
        assert!(Cli::try_parse_from(["dsitell", "compare", "a.json", "b.json"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "dsitell",
                "compare",
                "a.json",
                "b.json",
                "--fail-on",
                "health,timing",
                "--fail-on",
                "all",
                "--timing-threshold",
                "10",
                "--timing-min-count",
                "8",
                "--junit",
                "c.xml"
            ])
            .is_ok()
        );
        // A comparison is two captures, and a class is one of the six words.
        assert!(Cli::try_parse_from(["dsitell", "compare", "a.json"]).is_err());
        assert!(
            Cli::try_parse_from(["dsitell", "compare", "a", "b", "--fail-on", "anything"]).is_err()
        );
        assert!(Cli::try_parse_from(["dsitell", "matrix", "a.json", "b.json", "c.json"]).is_ok());
        assert!(
            Cli::try_parse_from(["dsitell", "matrix", "--markdown", "--all-timings", "a.json"])
                .is_ok()
        );
        // A matrix of nothing is a usage error, not an empty table.
        assert!(Cli::try_parse_from(["dsitell", "matrix"]).is_err());
        assert!(Cli::try_parse_from(["dsitell", "replay"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "replay", "a.json", "--out", "b.json"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "scrub", "in", "--out", "out"]).is_ok());
        assert!(Cli::try_parse_from(["dsitell", "scrub", "in"]).is_err());
        assert!(Cli::try_parse_from(["dsitell", "observe"]).is_err());
        // The options of the command this replaces are gone, not ignored.
        assert!(Cli::try_parse_from(["dsitell", "health", "--duration", "5"]).is_err());
    }

    #[test]
    fn the_clipboard_loop_pairs_the_two_fixture_captures_and_refuses_them_the_wrong_way_round() {
        let fixture = |name: &str| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/captures")
                .join(name)
        };
        let args = ClipboardArgs {
            set: fixture("sway-clipboard-set.json"),
            watch: fixture("sway-clipboard-outputs.json"),
        };
        assert!(matches!(run_clipboard(&args, true), Ok(Verdict::Clear)));

        let swapped = ClipboardArgs {
            set: fixture("sway-clipboard-outputs.json"),
            watch: fixture("sway-clipboard-set.json"),
        };
        let stopped = run_clipboard(&swapped, true).err().unwrap();
        assert_eq!(stopped.kind, "usage");
        assert!(stopped.message.contains("holds no clipboard set"));

        // A capture from another machine and boot is not paired at all.
        let other = ClipboardArgs {
            set: fixture("sway-clipboard-set.json"),
            watch: fixture("gnome-clipboard-outputs.json"),
        };
        assert_eq!(
            run_clipboard(&other, true).err().unwrap().kind,
            "clock_mismatch"
        );
    }

    #[test]
    fn the_audio_loop_pairs_the_two_fixture_captures_and_refuses_them_the_wrong_way_round() {
        let args = AudioArgs {
            play: fixture("sway-audio-play.json"),
            stream: fixture("sway-audio-stream.json"),
        };
        assert!(matches!(run_audio(&args, true), Ok(Verdict::Clear)));

        let swapped = AudioArgs {
            play: fixture("sway-audio-stream.json"),
            stream: fixture("sway-audio-play.json"),
        };
        let stopped = run_audio(&swapped, true).err().unwrap();
        assert_eq!(stopped.kind, "usage");
        assert!(stopped.message.contains("holds no audio play"));

        let not_a_stream = AudioArgs {
            play: fixture("sway-audio-play.json"),
            stream: fixture("sway-clipboard-outputs.json"),
        };
        let stopped = run_audio(&not_a_stream, true).err().unwrap();
        assert!(stopped.message.contains("holds no audio stream records"));
    }

    fn glass_args(names: &[&str]) -> GlassArgs {
        GlassArgs {
            captures: names.iter().map(|name| fixture(name)).collect(),
        }
    }

    #[test]
    fn input_to_pixels_pairs_the_fixture_captures_in_both_forms() {
        // The input form closes: Every step was seen and its frame captured.
        let input = glass_args(&[
            "sway-inject-keys.json",
            "sway-witness-markers.json",
            "sway-capture-witness-markers.json",
        ]);
        assert!(matches!(run_glass(&input, true), Ok(Verdict::Clear)));
        // The animation form does not: The route dropped a frame the
        // compositor presented.
        let animation = glass_args(&["sway-screen-animate.json", "sway-capture-markers.json"]);
        assert!(matches!(run_glass(&animation, true), Ok(Verdict::Failing)));
    }

    #[test]
    fn input_to_pixels_refuses_captures_of_the_wrong_kind_or_in_the_wrong_order() {
        let refusal = |names: &[&str]| {
            let stopped = run_glass(&glass_args(names), true).err().unwrap();
            assert_eq!(stopped.kind, "usage", "{}", stopped.message);
            stopped.message
        };
        // Two captures the wrong way round.
        let swapped = refusal(&["sway-capture-markers.json", "sway-screen-animate.json"]);
        assert!(
            swapped.contains("holds no frame of an animation"),
            "{swapped}"
        );
        // A capture that read no pixel.
        let unread = refusal(&["sway-screen-animate.json", "wlroots-sway.json"]);
        assert!(unread.contains("holds no marker reading"), "{unread}");
        assert!(unread.contains("--read-markers"), "{unread}");
        // Three captures with no injection first.
        let no_injection = refusal(&[
            "sway-witness-markers.json",
            "sway-inject-keys.json",
            "sway-capture-witness-markers.json",
        ]);
        assert!(
            no_injection.contains("holds no injection"),
            "{no_injection}"
        );
        // An animation where the witness belongs.
        let no_witness = refusal(&[
            "sway-inject-keys.json",
            "sway-screen-animate.json",
            "sway-capture-witness-markers.json",
        ]);
        assert!(no_witness.contains("--markers"), "{no_witness}");
        // A witness as the first of two.
        let two_of_three = refusal(&[
            "sway-witness-markers.json",
            "sway-capture-witness-markers.json",
        ]);
        assert!(two_of_three.contains("give three"), "{two_of_three}");
    }

    #[test]
    fn the_glass_document_uses_no_member_name_twice() {
        fn members(value: &serde_json::Value) -> usize {
            match value {
                serde_json::Value::Object(fields) => {
                    fields.len() + fields.values().map(members).sum::<usize>()
                }
                serde_json::Value::Array(items) => items.iter().map(members).sum(),
                _ => 0,
            }
        }
        let clock = crate::timing::ClockIdentity {
            machine_id: None,
            boot_id: None,
            instrument_clock_id: None,
        };
        let nothing = glass::Taken {
            clock: &clock,
            records: &[],
        };
        let report = glass::pair_animation(nothing, nothing, "wlr-screencopy");
        let document = GlassDocument {
            session: None,
            marked_capture: "a",
            injection_capture: None,
            read_capture: "c",
            clock: &clock,
            closed: report.closed(),
            report: &report,
        };
        let text = serde_json::to_string(&document).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        // A flattened member with a name the document already has would be
        // written twice, and a reader would keep only one of them.
        let written = text.matches("\":").count();
        assert_eq!(written, members(&value));
        assert_eq!(value["form"], "animation");
        assert_eq!(value["capture_route"], "wlr-screencopy");
        assert_eq!(value["closed"], false);
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/captures")
            .join(name)
    }

    fn compare_args(fail_on: &[&str]) -> CompareArgs {
        CompareArgs {
            baseline: fixture("pair-sway-before.json"),
            candidate: fixture("pair-sway-after.json"),
            fail_on: fail_on.iter().map(|class| (*class).to_owned()).collect(),
            timing_threshold: 25.0,
            timing_min_count: 5,
            junit: None,
        }
    }

    #[test]
    fn a_comparison_fails_only_on_the_classes_it_was_told_to() {
        // Differences alone are no failure.
        assert!(matches!(
            run_compare(&compare_args(&[]), true),
            Ok(Verdict::Clear)
        ));
        for class in [
            "findings",
            "health",
            "coverage",
            "interfaces",
            "timing",
            "all",
        ] {
            assert!(
                matches!(
                    run_compare(&compare_args(&[class]), true),
                    Ok(Verdict::Failing)
                ),
                "{class}"
            );
        }
        // A threshold the slower median does not pass leaves timing clear.
        let lenient = CompareArgs {
            timing_threshold: 80.0,
            ..compare_args(&["timing"])
        };
        assert!(matches!(run_compare(&lenient, true), Ok(Verdict::Clear)));
        // A capture against itself regresses in nothing.
        let same = CompareArgs {
            candidate: fixture("pair-sway-before.json"),
            ..compare_args(&["all"])
        };
        assert!(matches!(run_compare(&same, true), Ok(Verdict::Clear)));

        let bad = CompareArgs {
            timing_threshold: f64::NAN,
            ..compare_args(&[])
        };
        assert_eq!(run_compare(&bad, true).err().unwrap().kind, "usage");
    }

    #[test]
    fn the_classes_asked_for_are_read_once_each_and_all_means_every_one() {
        let asked = |classes: &[&str]| {
            classes_asked(&classes.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(asked(&[]), Vec::<RegressionClass>::new());
        assert_eq!(
            asked(&["timing", "health", "timing"]),
            [RegressionClass::Health, RegressionClass::Timing]
        );
        assert_eq!(asked(&["health", "all"]), RegressionClass::ALL);
    }

    #[test]
    fn a_class_that_was_not_asked_for_is_skipped_in_the_junit_report_and_never_passed() {
        let read = |name: &str| {
            let path = fixture(name);
            (source_name(&path), capture::read(&path).unwrap())
        };
        let comparison = compare::compare(
            &read("pair-sway-before.json"),
            &read("pair-sway-after.json"),
            TimingPolicy::default(),
        );
        let xml = junit_of_comparison(
            &comparison,
            &[RegressionClass::Timing, RegressionClass::Health],
        )
        .to_xml();
        assert!(xml.contains("tests=\"5\""), "{xml}");
        assert!(xml.contains("failures=\"2\""), "{xml}");
        assert!(xml.contains("skipped=\"3\""), "{xml}");
        assert!(xml.contains("not named with --fail-on"));
        assert!(xml.contains("ext_image_copy.request_to_ready"));

        // A capture against itself, with every class asked for: Each class
        // passes, since each had something to compare.
        let same = compare::compare(
            &read("pair-sway-before.json"),
            &read("pair-sway-before.json"),
            TimingPolicy::default(),
        );
        let xml = junit_of_comparison(&same, &RegressionClass::ALL).to_xml();
        assert!(
            xml.contains("failures=\"0\"") && xml.contains("skipped=\"0\""),
            "{xml}"
        );

        // Two captures with no figure in common give timing nothing to
        // compare, and it is skipped although it was asked for.
        let apart = compare::compare(
            &read("gnome.json"),
            &read("no-wayland.json"),
            TimingPolicy::default(),
        );
        let xml = junit_of_comparison(&apart, &RegressionClass::ALL).to_xml();
        assert!(xml.contains("gave this class nothing to compare"), "{xml}");
    }

    #[test]
    fn a_publishable_set_is_redacted_as_one_and_its_manifest_holds_each_files_digest() {
        let read =
            |file: &str, name: &str| (name.to_owned(), capture::read(&fixture(file)).unwrap());
        let taken = [
            read("wlroots-sway.json", "example-sway-observe.json"),
            read("pair-sway-before.json", "before.json"),
            read("redaction.json", "saturn-desk.json"),
        ];
        let set = publishable_set(&taken, 2, bundle::Asked::default()).unwrap();
        assert_eq!(set.files.len(), 3);
        for (file, text) in set.files.iter().zip(&set.texts) {
            assert_eq!(file.bytes, text.len());
            assert_eq!(file.sha256, fingerprint::sha256_hex(text.as_bytes()));
            assert_eq!(file.sha256.len(), 64);
            // Each copy is still a capture, and says its counts are the set's.
            let copy = capture::parse(text, &file.file).unwrap();
            assert_eq!(copy.records.len(), file.records);
            assert!(text.contains("\"redaction_covers\""));
            assert!(text.contains("\"health\""));
        }
        // A host name in a file name is replaced as it is in the capture.
        let names: Vec<&str> = set.files.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(names[1], "before.json");
        assert!(
            !names.iter().any(|n| n.contains("saturn-desk")),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n.contains("example-sway")),
            "{names:?}"
        );
        assert!(!names.iter().any(|n| n.contains('<')), "{names:?}");

        // The two captures of one machine and one boot still share a clock,
        // and the third machine got a placeholder of its own.
        let copies: Vec<(String, Capture)> = set
            .files
            .iter()
            .zip(&set.texts)
            .map(|(file, text)| (file.file.clone(), capture::parse(text, &file.file).unwrap()))
            .collect();
        assert!(timing_report::shared_clock(&copies[..2]).is_ok());
        let machine = |index: usize| copies[index].1.clock.machine_id.clone().unwrap();
        assert!(machine(0).starts_with("<machine-id-"), "{}", machine(0));
        assert_eq!(machine(0), machine(1));
        assert_ne!(machine(0), machine(2));
        // A machine has the placeholder a bundle of one of its files gives
        // it, so a copy from a set and a bundle made apart still agree.
        let (alone, _) = bundle::redact(&taken[0].1, bundle::Asked::default());
        assert_eq!(alone.clock.machine_id, Some(machine(0)));
        assert!(timing_report::shared_clock(&copies).is_err());

        let manifest: serde_json::Value = serde_json::from_str(&set.manifest).unwrap();
        assert_eq!(manifest["schema_version"], "v1");
        assert_eq!(manifest["files_not_taken"], 2);
        assert_eq!(manifest["files"][0]["sha256"], set.files[0].sha256.as_str());
        assert!(!set.manifest.contains("saturn-desk\""));
        assert!(!set.manifest.contains("mlindqvist"));
    }

    #[test]
    fn a_replay_writes_one_capture_and_refuses_to_write_several_into_one_file() {
        let several = ReplayArgs {
            captures: vec![fixture("gnome.json"), fixture("kde.json")],
            out: Some(PathBuf::from("/nonexistent/dsi-tools/out.json")),
        };
        let stopped = run_replay(&several, true).err().unwrap();
        assert_eq!(stopped.kind, "usage");
        assert!(stopped.message.contains("2 were given"));

        let both = ReplayArgs {
            captures: vec![fixture("gnome.json"), fixture("kde.json")],
            out: None,
        };
        assert!(matches!(run_replay(&both, true), Ok(Verdict::Clear)));
    }

    #[test]
    fn each_state_maps_to_one_junit_verdict() {
        let verdict = |state, strict| match junit_verdict(state, strict) {
            JunitVerdict::Passed => "passed",
            JunitVerdict::Failed => "failed",
            JunitVerdict::Skipped => "skipped",
        };
        assert_eq!(verdict(State::Working, false), "passed");
        assert_eq!(verdict(State::Present, false), "passed");
        assert_eq!(verdict(State::Broken, false), "failed");
        assert_eq!(verdict(State::Absent, false), "passed");
        assert_eq!(verdict(State::Absent, true), "failed");
        // What was not looked at is never reported as a pass, strict or not.
        for strict in [false, true] {
            assert_eq!(verdict(State::NotExamined, strict), "skipped");
            assert_eq!(verdict(State::Assumed, strict), "skipped");
        }
    }

    #[test]
    fn a_file_that_is_not_a_capture_stops_the_command() {
        let stopped =
            read_captures(&[PathBuf::from("/nonexistent/dsi-tools/capture.json")]).unwrap_err();
        assert_eq!(stopped.kind, "unreadable");

        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let stopped = read_captures(&[manifest]).unwrap_err();
        assert_eq!(stopped.kind, "not_a_capture");
    }

    /// The file of a capture whose command has not ended is absent, empty or
    /// cut off. The message says which, and when a capture comes to be at
    /// its path, and does not say that a command is running.
    #[test]
    fn a_capture_that_is_not_written_yet_is_said_to_be_that() {
        let absent = Stopped::from(ReadFault::Absent {
            source: "wit.json".to_owned(),
        });
        assert_eq!(absent.kind, "unreadable");
        assert!(
            absent
                .message
                .starts_with("wit.json: there is no such file. A capture")
        );
        assert!(absent.message.contains("--duration"), "{}", absent.message);

        let empty = Stopped::from(capture::parse("", "wit.json").unwrap_err());
        assert_eq!(empty.kind, "not_a_capture");
        assert!(empty.message.starts_with("wit.json: it is empty"));
        assert!(empty.message.contains("--duration"), "{}", empty.message);

        let cut =
            Stopped::from(capture::parse("{\n  \"schema_version\": \"v1\",", "w").unwrap_err());
        assert_eq!(cut.kind, "not_a_capture");
        assert!(
            cut.message.starts_with("w: not a whole capture"),
            "{}",
            cut.message
        );

        for stopped in [&absent, &empty, &cut] {
            assert!(
                !stopped.message.contains("is running"),
                "{}",
                stopped.message
            );
            assert!(!stopped.message.ends_with('.'), "{}", stopped.message);
        }

        // Every other fault is worded as it was.
        let other = capture::parse("sh: command not found", "w").unwrap_err();
        assert_eq!(Stopped::from(other.clone()).message, other.to_string());
    }

    // ── dsitell connects to nothing ─────────────────────────────────────────

    /// The modules that reach the system, and the two applications that use
    /// them. Nothing dsitell is built from may name one.
    const OFF_LIMITS: [&str; 9] = [
        "transport",
        "dissect",
        "dissector",
        "drive",
        "observe",
        "environment",
        "cli",
        "dsisee",
        "dsido",
    ];

    /// What only code that reaches a bus, a compositor, `PipeWire` or another
    /// program has reason to name.
    const SYSTEM_ACCESS: [&str; 7] = [
        "zbus::",
        "wayland_client",
        "wayland_protocols",
        "ashpd::",
        "reis::",
        "Command::new",
        "tokio::",
    ];

    /// A source file without its tests and without its comments, which may
    /// name anything.
    fn shipped_source(path: &Path) -> String {
        let text = std::fs::read_to_string(path).unwrap();
        let end = ["#[cfg(test)]", "#[cfg(all(test"]
            .iter()
            .filter_map(|marker| text.find(marker))
            .min()
            .unwrap_or(text.len());
        text[..end]
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The top-level modules a source names through `crate::`, whether one at
    /// a time or in a braced list.
    fn modules_named(source: &str) -> BTreeSet<String> {
        let ident = |text: &str| -> String {
            text.chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect()
        };
        let mut named = BTreeSet::new();
        for (at, _) in source.match_indices("crate::") {
            let rest = &source[at + "crate::".len()..];
            if let Some(list) = rest.strip_prefix('{') {
                // Nested braces belong to an item of the list, which starts
                // with the module name either way.
                let mut depth = 0_usize;
                let mut item_start = true;
                for (i, c) in list.char_indices() {
                    match c {
                        '{' => depth += 1,
                        '}' if depth == 0 => break,
                        '}' => depth -= 1,
                        ',' if depth == 0 => item_start = true,
                        c if item_start && depth == 0 && !c.is_whitespace() => {
                            named.insert(ident(&list[i..]));
                            item_start = false;
                        }
                        _ => {}
                    }
                }
            } else {
                named.insert(ident(rest));
            }
        }
        named.remove("");
        named
    }

    /// The files of a top-level module: `src/<name>.rs`, and everything under
    /// `src/<name>/` except test files.
    fn files_of(module: &str) -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && path.file_name().is_some_and(|n| n != "tests.rs")
                {
                    out.push(path);
                }
            }
        }
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        let single = src.join(format!("{module}.rs"));
        if single.exists() {
            files.push(single);
        }
        walk(&src.join(module), &mut files);
        files
    }

    #[test]
    fn the_loop_document_uses_no_member_name_twice() {
        let report = closed_loop::pair(
            &[],
            &[],
            &crate::timing::ClockIdentity {
                machine_id: None,
                boot_id: None,
                instrument_clock_id: None,
            },
        );
        let document = LoopDocument {
            injection_capture: "inject.json",
            witness_capture: "witness.json",
            clock: &crate::timing::ClockIdentity {
                machine_id: None,
                boot_id: None,
                instrument_clock_id: None,
            },
            closed: report.closed(),
            report: &report,
        };
        let text = serde_json::to_string(&document).unwrap();
        // The report has members named `injection` and `witness` of its own,
        // which is why the files are not under those names.
        for member in [
            "injection",
            "witness",
            "injection_capture",
            "witness_capture",
        ] {
            assert_eq!(
                text.matches(&format!("\"{member}\":")).count(),
                1,
                "{member}"
            );
        }
        // An injection with no step a window can see is not a closed loop.
        assert!(text.contains("\"closed\":false"));
    }

    #[test]
    fn nothing_dsitell_is_built_from_reaches_the_system() {
        let mut reached: BTreeSet<String> = BTreeSet::new();
        let mut to_visit = vec!["dsitell".to_owned()];
        while let Some(module) = to_visit.pop() {
            if !reached.insert(module.clone()) {
                continue;
            }
            let files = files_of(&module);
            assert!(
                !files.is_empty(),
                "no source file for the module `{module}`"
            );
            for file in files {
                let source = shipped_source(&file);
                for access in SYSTEM_ACCESS {
                    assert!(
                        !source.contains(access),
                        "{} names {access}, and dsitell is built from it",
                        file.display()
                    );
                }
                to_visit.extend(modules_named(&source));
            }
        }

        for module in OFF_LIMITS {
            assert!(
                !reached.contains(module),
                "dsitell reaches the module `{module}`: {reached:?}"
            );
        }
        // The walk found what dsitell is known to use, so an empty result is
        // not what makes it pass.
        for module in [
            "bundle",
            "capture",
            "fingerprint",
            "lens",
            "record",
            "report",
            "timing",
        ] {
            assert!(reached.contains(module), "the walk missed `{module}`");
        }
    }

    #[test]
    fn the_module_walk_reads_single_and_braced_imports() {
        let named = modules_named(
            "use crate::capture::{self, Capture};\nuse crate::{bundle, lens::{health, findings}, \
             report};\nlet x = crate::timing::monotonic_now_ns();",
        );
        let expected: BTreeSet<String> = ["bundle", "capture", "lens", "report", "timing"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(named, expected);
    }
}
