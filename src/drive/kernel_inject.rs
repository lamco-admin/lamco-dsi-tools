//! Injection through the kernel: A uinput device, created and written by the
//! `dsido-uinput` helper.
//!
//! Everything here reaches the focused window of a live desktop, and below
//! that every program that reads input devices. Only `dsido` calls it.
//!
//! `dsido` itself opens nothing. It starts the helper, hands it the steps,
//! and turns what the helper reports into records: Who the helper ran as and
//! what the uinput node was, the device, and each step with the two times the
//! helper read around its write. The helper needs the right to open
//! `/dev/uinput`. A user who lacks it is told so as a refusal, and may name a
//! program to start the helper with (`--elevate-with`); `dsido` never raises
//! its own rights and never asks for a password.
//!
//! The device sends kernel key codes, and the compositor's active layout
//! decides what they produce. Nothing on this route can read that layout.

use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::injection::{self, Injection, KERNEL, Sent};
use super::kernel_protocol::{self as protocol, Report, Request};
use super::vocabulary::{Action, ActionArgs, Touch};
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::Fault;

/// The helper's file name, looked for beside `dsido`.
const HELPER_NAME: &str = "dsido-uinput";

#[derive(clap::Parser)]
pub(crate) struct KernelInjectArgs {
    #[command(flatten)]
    pub action: ActionArgs,

    #[command(flatten)]
    pub start: HelperArgs,
}

/// Arguments for `kernel replay`: The capture whose action is sent again, and
/// how the helper is started.
#[derive(clap::Parser)]
pub(crate) struct KernelReplayArgs {
    /// The capture `dsido <route> inject --out` wrote, whose action is sent again
    pub capture: PathBuf,

    #[command(flatten)]
    pub start: HelperArgs,
}

/// How the helper is started, as the command line gives it.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct HelperArgs {
    /// The helper program (default: dsido-uinput in the directory dsido is in)
    #[arg(long, value_name = "path")]
    pub helper: Option<PathBuf>,

    /// A program to start the helper with, which is how the helper gets rights the user lacks (for example sudo)
    #[arg(long, value_name = "program")]
    pub elevate_with: Option<String>,

    /// How long the new device is given before the first step, in milliseconds
    #[arg(long, default_value_t = 500)]
    pub settle_ms: u64,

    /// How long the device is kept after the last step before it is removed, in milliseconds
    #[arg(long, default_value_t = SETTLE_AFTER_MS)]
    pub settle_after_ms: u64,
}

/// How long the device is kept after the last step unless the line says
/// otherwise. A reader takes the last frame when it next reads the device,
/// and a device that is gone by then has taken its unread events with it.
/// The helper kept it a fixed 100 ms before this could be said.
pub(crate) const SETTLE_AFTER_MS: u64 = 250;

/// How the helper is started.
#[derive(Debug, Clone)]
pub(crate) struct HelperStart {
    pub helper: Option<PathBuf>,
    pub elevate_with: Option<String>,
    pub settle_ms: u64,
    pub settle_after_ms: u64,
}

impl From<&HelperArgs> for HelperStart {
    fn from(args: &HelperArgs) -> Self {
        Self {
            helper: args.helper.clone(),
            elevate_with: args.elevate_with.clone(),
            settle_ms: args.settle_ms,
            settle_after_ms: args.settle_after_ms,
        }
    }
}

/// The helper named on the command line, or the one beside this program.
fn helper_path(named: Option<&PathBuf>) -> Result<PathBuf, Fault> {
    if let Some(path) = named {
        return Ok(path.clone());
    }
    let own = std::env::current_exe()
        .map_err(|e| Fault::failed(format!("finding where dsido itself is: {e}")))?;
    Ok(own.with_file_name(HELPER_NAME))
}

fn helper_started_record(start: &HelperStart, requested_ns: u64) -> Record {
    let mut fields = vec![("helper".to_owned(), Native::Str(HELPER_NAME.to_owned()))];
    fields.push((
        "started_with".to_owned(),
        start.elevate_with.clone().map_or(Native::Null, Native::Str),
    ));
    fields.push(("settle_ms".to_owned(), Native::U64(start.settle_ms)));
    fields.push((
        "settle_after_ms".to_owned(),
        Native::U64(start.settle_after_ms),
    ));
    let mut record = Record::observed_at(
        KERNEL.mechanism(),
        "helper_started",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(fields),
        requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record
}

fn helper_stamp(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

fn optional<T>(value: Option<T>, wrap: impl FnOnce(T) -> Native) -> Native {
    value.map_or(Native::Null, wrap)
}

/// A file mode as the four octal digits a person reads it as.
fn octal(mode: u32) -> Native {
    Native::Str(format!("{mode:04o}"))
}

/// The device the helper made, with when it was asked for and when it was
/// there.
fn device_created_record(created: protocol::MadeDevice) -> Record {
    let mut record = Record::observed_at(
        KERNEL.mechanism(),
        "device_created",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("name".to_owned(), Native::Str(created.name)),
            ("syspath".to_owned(), optional(created.syspath, Native::Str)),
            ("devnode".to_owned(), optional(created.devnode, Native::Str)),
            (
                "capabilities".to_owned(),
                Native::List(created.capabilities.into_iter().map(Native::Str).collect()),
            ),
            ("axes".to_owned(), axes_native(&created.axes)),
        ]),
        created.created_ns,
    );
    record.stamps = vec![
        helper_stamp("requested", created.requested_ns),
        helper_stamp("created", created.created_ns),
    ];
    record
}

/// The end of the device. The whole of its time is in four stamps: A reader
/// had from `created` of `device_created` to `first_event` to find the
/// device, and from `last_event` to `destroy_requested` to take what was
/// written.
fn device_destroyed_record(
    at_ns: u64,
    (first_event_ns, last_event_ns): (Option<u64>, Option<u64>),
    destroy_requested_ns: Option<u64>,
    frames_written: u64,
) -> Record {
    let mut record = Record::observed_at(
        KERNEL.mechanism(),
        "device_destroyed",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("frames_written".to_owned(), Native::U64(frames_written)),
            (
                "kept_after_last_event_ns".to_owned(),
                optional(
                    destroy_requested_ns
                        .zip(last_event_ns)
                        .and_then(|(let_go, last)| let_go.checked_sub(last)),
                    Native::U64,
                ),
            ),
        ]),
        at_ns,
    );
    record.stamps = [
        ("first_event", first_event_ns),
        ("last_event", last_event_ns),
        ("destroy_requested", destroy_requested_ns),
        ("destroyed", Some(at_ns)),
    ]
    .into_iter()
    .filter_map(|(role, at)| Some(helper_stamp(role, at?)))
    .collect();
    record
}

/// One report of the helper as its record, or the fault it ends the route
/// with. Every time in a report is the helper's reading of the clock `dsido`
/// reads, so the stamps are on the instrument's clock.
fn record_of(
    report: Report,
    injection: &Injection,
    arrival_ns: u64,
) -> Result<Option<Record>, Fault> {
    let record = match report {
        Report::Privilege {
            real_uid,
            effective_uid,
            real_gid,
            effective_gid,
            node,
            node_present,
            node_mode,
            node_uid,
            node_gid,
        } => Record::observed_at(
            KERNEL.mechanism(),
            "privilege",
            Kind::Snapshot,
            Native::Map(vec![
                ("real_uid".to_owned(), Native::U32(real_uid)),
                ("effective_uid".to_owned(), Native::U32(effective_uid)),
                ("real_gid".to_owned(), Native::U32(real_gid)),
                ("effective_gid".to_owned(), Native::U32(effective_gid)),
                ("node".to_owned(), Native::Str(node)),
                ("node_present".to_owned(), Native::Bool(node_present)),
                ("node_mode".to_owned(), optional(node_mode, octal)),
                ("node_uid".to_owned(), optional(node_uid, Native::U32)),
                ("node_gid".to_owned(), optional(node_gid, Native::U32)),
            ]),
            arrival_ns,
        ),
        Report::DeviceCreated(created) => device_created_record(*created),
        Report::Settled {
            settle_ms,
            started_ns,
            ended_ns,
        } => injection::settle_record(&KERNEL, settle_ms, (started_ns, ended_ns)),
        Report::Step {
            seq,
            step,
            requested_ns,
            written_ns,
        } => {
            let sent = Sent {
                step,
                seq,
                requested_ns,
                written_ns,
                // The kernel stamps the event when it takes it, and nothing
                // hands that time back to the writer.
                protocol: None,
                native: vec![(
                    "written_by".to_owned(),
                    Native::Str("the helper, to the uinput device".to_owned()),
                )],
            };
            return Ok(injection::step_record(&KERNEL, &sent, injection.extent));
        }
        Report::DeviceDestroyed {
            at_ns,
            first_event_ns,
            last_event_ns,
            destroy_requested_ns,
            frames_written,
        } => device_destroyed_record(
            at_ns,
            (first_event_ns, last_event_ns),
            destroy_requested_ns,
            frames_written,
        ),
        Report::Refused { message } => return Err(Fault::refused(message)),
        Report::NotAvailable { message } => return Err(Fault::not_available(message)),
        Report::Failed { message } => return Err(Fault::failed(message)),
        Report::Usage { message } => {
            return Err(Fault::failed(format!(
                "the helper did not take the request: {message}"
            )));
        }
    };
    Ok(Some(record))
}

/// The absolute axes the helper made the device with, as it reported them.
fn axes_native(axes: &[protocol::Axis]) -> Native {
    Native::List(
        axes.iter()
            .map(|axis| {
                Native::Map(vec![
                    ("name".to_owned(), Native::Str(axis.name.clone())),
                    ("minimum".to_owned(), Native::I32(axis.minimum)),
                    ("maximum".to_owned(), Native::I32(axis.maximum)),
                    ("resolution_per_mm".to_owned(), Native::I32(axis.resolution)),
                ])
            })
            .collect(),
    )
}

/// One of the two position axes as the device advertises it, by its name
/// among the axes the helper reported. Not read for a helper that reported
/// none.
fn advertised(axes: &[protocol::Axis], name: &str) -> Native {
    axes.iter().find(|axis| axis.name == name).map_or_else(
        || Native::not_read("the helper reported no such axis of the device"),
        |axis| {
            Native::Map(vec![
                ("axis".to_owned(), Native::Str(axis.name.clone())),
                ("minimum".to_owned(), Native::I32(axis.minimum)),
                ("maximum".to_owned(), Native::I32(axis.maximum)),
                ("resolution_per_mm".to_owned(), Native::I32(axis.resolution)),
            ])
        },
    )
}

/// What nothing on this route says of a touch: Which output it is on.
const OUTPUT_NOT_READ: &str = "which output a touchscreen is mapped to, or whether to the whole \
                               of the desktop, is the compositor's to decide, and nothing on \
                               this route reads it: A uinput device names no output";

/// How the positions of a touch map into the range the device advertises.
///
/// A position of `--extent` is the axis value itself, since the two position
/// axes go from 0 to the extent less one. What a reader of the device then
/// has is the position's share of the way across each axis, which is
/// recorded beside it. Where on a screen that is depends on which output the
/// desktop maps the touchscreen to, which this route cannot read.
fn touch_mapping_record(
    injection: &Injection,
    axes: &[protocol::Axis],
    arrival_ns: u64,
) -> Option<Record> {
    let ends = match &injection.action {
        Action::Touch(Touch::Tap { at }) => vec![("down_and_up", *at)],
        Action::Touch(Touch::Drag { from, to, .. }) => vec![("down", *from), ("up", *to)],
        _ => return None,
    };
    let share = |at: u32, of: u32| f64::from(at) / f64::from(of.max(1));
    let positions = ends
        .into_iter()
        .map(|(which, point)| {
            Native::Map(vec![
                ("which".to_owned(), Native::Str(which.to_owned())),
                ("x".to_owned(), Native::U32(point.x)),
                ("y".to_owned(), Native::U32(point.y)),
                ("axis_x".to_owned(), Native::U32(point.x)),
                ("axis_y".to_owned(), Native::U32(point.y)),
                (
                    "x_share".to_owned(),
                    Native::F64(share(point.x, injection.extent.width)),
                ),
                (
                    "y_share".to_owned(),
                    Native::F64(share(point.y, injection.extent.height)),
                ),
            ])
        })
        .collect();
    Some(Record::observed_at(
        KERNEL.mechanism(),
        "touch_mapping",
        Kind::Snapshot,
        Native::Map(vec![
            (
                "advertised_x".to_owned(),
                advertised(axes, "ABS_MT_POSITION_X"),
            ),
            (
                "advertised_y".to_owned(),
                advertised(axes, "ABS_MT_POSITION_Y"),
            ),
            (
                "how".to_owned(),
                Native::Str(
                    "a position of the extent is the axis value: The position axes go from 0 to \
                     the extent less one, and x_share and y_share are the position over the \
                     extent"
                        .to_owned(),
                ),
            ),
            ("positions".to_owned(), Native::List(positions)),
            ("output".to_owned(), Native::not_read(OUTPUT_NOT_READ)),
        ]),
        arrival_ns,
    ))
}

/// Whose keymap decides what the keys produce: The compositor's active one,
/// which this route has no way to read.
fn keymap_record(arrival_ns: u64) -> Record {
    injection::keymap_record(
        &KERNEL,
        vec![
            (
                "whose".to_owned(),
                Native::Str(
                    "the compositor's active layout, applied to the key codes of a kernel device"
                        .to_owned(),
                ),
            ),
            (
                "layout".to_owned(),
                Native::not_read(
                    "a uinput device carries key codes and no keymap, and nothing on this route \
                     says which layout the desktop applies; the keys sent are those of a US \
                     layout",
                ),
            ),
        ],
        arrival_ns,
    )
}

/// A helper that ended with an exit code and no report that explains it.
fn fault_of_exit(code: Option<i32>, stderr: &str) -> Fault {
    let said = stderr.trim();
    let said = if said.is_empty() {
        String::new()
    } else {
        format!(": {said}")
    };
    match code {
        Some(protocol::EXIT_REFUSED) => Fault::refused(format!("the helper was refused{said}")),
        Some(protocol::EXIT_NOT_AVAILABLE) => {
            Fault::not_available(format!("the helper found no uinput{said}"))
        }
        Some(code) => Fault::failed(format!("the helper ended with exit code {code}{said}")),
        None => Fault::failed(format!("the helper was ended by a signal{said}")),
    }
}

/// Wait for a witness's seat to have touch, record the wait, and give the
/// helper the go-ahead for the first step. The steps go either way: A touch
/// with nowhere to arrive reaches nothing, and `dsitell loop` says what the
/// seat had.
async fn go_ahead_after_touch(
    wait: &injection::WitnessTouch,
    stdin: &mut Option<tokio::process::ChildStdin>,
    records: &mut Vec<Record>,
) {
    let waited =
        injection::wait_for_touch(wait, crate::transport::machine::witnesses_announced).await;
    records.push(injection::touch_wait_record(&KERNEL, &waited));
    if let Some(mut input) = stdin.take() {
        // A helper that has ended meanwhile says why on its standard output.
        let _ = input
            .write_all(format!("{}\n", protocol::GO_AHEAD).as_bytes())
            .await;
    }
}

/// Read the helper's reports until it ends, turning each into its record,
/// and give the go-ahead after the settle where one was asked for. The fault
/// of a report that ends the helper comes back.
async fn read_reports(
    mut lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    (injection, touch_wait): (&Injection, Option<&injection::WitnessTouch>),
    stdin: &mut Option<tokio::process::ChildStdin>,
    records: &mut Vec<Record>,
) -> Option<Fault> {
    let mut ended: Option<Fault> = None;
    let mut device_seen = false;
    while let Ok(Some(text)) = lines.next_line().await {
        let arrival_ns = timing::monotonic_now_ns();
        let Ok(report) = serde_json::from_str::<Report>(&text) else {
            // A program the helper was started with may print lines of its
            // own, and they are not the helper's.
            tracing::debug!("not a report of the helper: {text}");
            continue;
        };
        let made_with = match &report {
            Report::DeviceCreated(made) => Some(made.axes.clone()),
            _ => None,
        };
        let settled = matches!(report, Report::Settled { .. });
        match record_of(report, injection, arrival_ns) {
            Ok(record) => records.extend(record),
            Err(fault) => ended = Some(fault),
        }
        if let Some(axes) = made_with.filter(|_| !device_seen) {
            device_seen = true;
            if injection::presses_keys(&injection.plan) {
                records.push(keymap_record(timing::monotonic_now_ns()));
            }
            records.extend(touch_mapping_record(
                injection,
                &axes,
                timing::monotonic_now_ns(),
            ));
        }
        if let Some(wait) = touch_wait.filter(|_| settled) {
            go_ahead_after_touch(wait, stdin, records).await;
        }
    }
    ended
}

/// Start the helper, hand it the steps and record what it reports. Each
/// record is added to `records` as it is made, so that what the helper had
/// reported before it fell short is kept.
///
/// With `touch_wait`, a touch's helper is asked to wait after its settle for
/// the go-ahead, which is given once a witness's note says its seat has
/// touch ([`go_ahead_after_touch`]). The first step is requested after it.
async fn inject(
    injection: &Injection,
    (start, touch_wait): (&HelperStart, Option<&injection::WitnessTouch>),
    records: &mut Vec<Record>,
) -> Result<(), Fault> {
    let helper = helper_path(start.helper.as_ref())?;
    let touch_wait = touch_wait.filter(|_| injection::touches(&injection.plan));
    let request = Request {
        protocol: protocol::PROTOCOL.to_owned(),
        steps: injection.plan.steps.clone(),
        extent: injection.extent,
        settle_ms: start.settle_ms,
        settle_after_ms: start.settle_after_ms,
        go_ahead: touch_wait.is_some(),
    };
    protocol::validate(&request).map_err(Fault::failed)?;
    let line = serde_json::to_string(&request)
        .map_err(|e| Fault::failed(format!("writing the request for the helper: {e}")))?;

    records.push(injection::action_record(
        &KERNEL,
        injection,
        timing::monotonic_now_ns(),
    ));
    let mut command = match &start.elevate_with {
        Some(program) => {
            let mut command = tokio::process::Command::new(program);
            command.arg(&helper);
            command
        }
        None => tokio::process::Command::new(&helper),
    };
    records.push(helper_started_record(start, timing::monotonic_now_ns()));
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            let program = start
                .elevate_with
                .clone()
                .unwrap_or_else(|| helper.display().to_string());
            if e.kind() == std::io::ErrorKind::NotFound {
                Fault::not_available(format!(
                    "`{program}` was not found. The helper is the program {HELPER_NAME}, built \
                     with the kernel feature; name it with --helper"
                ))
            } else {
                Fault::failed(format!("starting `{program}`: {e}"))
            }
        })?;

    let broken = |what: &str| Fault::failed(format!("the helper's {what} could not be reached"));
    let mut stdin = child.stdin.take().ok_or_else(|| broken("standard input"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| broken("standard output"))?;
    // A helper that was refused before it read anything has closed its end.
    let _ = stdin.write_all(format!("{line}\n").as_bytes()).await;
    // A helper that waits for the go-ahead keeps its input until it is given.
    let mut stdin = touch_wait.is_some().then_some(stdin);

    let ended = read_reports(
        BufReader::new(stdout).lines(),
        (injection, touch_wait),
        &mut stdin,
        records,
    )
    .await;
    drop(stdin);
    let output = child
        .wait_with_output()
        .await
        .map_err(|e| Fault::failed(format!("waiting for the helper to end: {e}")))?;
    if let Some(fault) = ended {
        return Err(fault);
    }
    if !output.status.success() {
        return Err(fault_of_exit(
            output.status.code(),
            &String::from_utf8_lossy(&output.stderr),
        ));
    }
    Ok(())
}

struct KernelInjector {
    descriptor: Descriptor,
    injection: Injection,
    start: HelperStart,
    touch_wait: Option<injection::WitnessTouch>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for KernelInjector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let mut records = Vec::new();
        let asked = (&self.start, self.touch_wait.as_ref());
        match inject(&self.injection, asked, &mut records).await {
            Ok(()) => Ok(records),
            Err(fault) => Err(FellShort::after(records, fault)),
        }
    }
}

/// The injector of the kernel route. With `touch_wait`, the first step of a
/// touch waits after the device's settle until a witness's seat has touch.
pub(crate) fn injector(
    injection: Injection,
    start: HelperStart,
    touch_wait: Option<injection::WitnessTouch>,
) -> Box<dyn Dissector> {
    Box::new(KernelInjector {
        descriptor: KERNEL.descriptor(),
        injection,
        start,
        touch_wait,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::vocabulary::{Action, Extent, Step};
    use crate::transport::FaultKind;

    fn typing() -> Injection {
        Injection::of(
            Action::Text("a".to_owned()),
            Extent {
                width: 1920,
                height: 1080,
            },
        )
    }

    #[test]
    fn a_written_step_is_recorded_with_the_two_times_the_helper_read() {
        let report = Report::Step {
            seq: 1,
            step: Step::Key {
                code: 30,
                pressed: false,
            },
            requested_ns: 5_000,
            written_ns: 5_400,
        };
        let record = record_of(report, &typing(), 9_000).unwrap().unwrap();
        assert_eq!(record.member, "key");
        assert_eq!(record.mechanism_id, "inject-kernel");
        assert_eq!(record.stamp("requested").unwrap().value_ns, 5_000);
        assert_eq!(record.stamp("sent").unwrap().value_ns, 5_400);
        // No time of the kernel's own comes back to the writer.
        assert_eq!(record.stamps.len(), 2);
        assert_eq!(
            record.field("state").and_then(Native::as_str),
            Some("released")
        );
        assert!(record.field("written_by").is_some());
    }

    #[test]
    fn who_the_helper_ran_as_and_what_the_node_was_are_a_record() {
        let report = Report::Privilege {
            real_uid: 1000,
            effective_uid: 1000,
            real_gid: 1000,
            effective_gid: 1000,
            node: "/dev/uinput".to_owned(),
            node_present: true,
            node_mode: Some(0o660),
            node_uid: Some(0),
            node_gid: Some(995),
        };
        let record = record_of(report, &typing(), 7).unwrap().unwrap();
        assert_eq!(record.member, "privilege");
        assert_eq!(
            record.field("node_mode").and_then(Native::as_str),
            Some("0660")
        );
        assert_eq!(record.field("node_gid").and_then(Native::as_u64), Some(995));
        assert_eq!(
            record.field("effective_uid").and_then(Native::as_u64),
            Some(1000)
        );

        let absent = Report::Privilege {
            real_uid: 0,
            effective_uid: 0,
            real_gid: 0,
            effective_gid: 0,
            node: "/dev/uinput".to_owned(),
            node_present: false,
            node_mode: None,
            node_uid: None,
            node_gid: None,
        };
        let record = record_of(absent, &typing(), 7).unwrap().unwrap();
        assert!(matches!(record.field("node_mode"), Some(Native::Null)));
    }

    #[test]
    fn the_device_is_an_operation_with_when_it_was_asked_for_and_when_it_was_there() {
        let report = Report::DeviceCreated(Box::new(protocol::MadeDevice {
            name: "dsido virtual input".to_owned(),
            syspath: Some("/sys/devices/virtual/input/input31".to_owned()),
            devnode: None,
            capabilities: vec!["keys 1 to 248".to_owned()],
            axes: vec![protocol::Axis {
                name: "ABS_MT_POSITION_X".to_owned(),
                minimum: 0,
                maximum: 1919,
                resolution: 4,
            }],
            requested_ns: 100,
            created_ns: 900,
        }));
        let record = record_of(report, &typing(), 1_000).unwrap().unwrap();
        assert_eq!(record.member, "device_created");
        assert_eq!(record.stamp("requested").unwrap().value_ns, 100);
        assert_eq!(record.stamp("created").unwrap().value_ns, 900);
        assert!(matches!(record.field("devnode"), Some(Native::Null)));
        // The range and the resolution a reader of the device is told.
        let axes = record.field("axes").and_then(Native::as_list).unwrap();
        assert_eq!(
            axes[0].get("name").and_then(Native::as_str),
            Some("ABS_MT_POSITION_X")
        );
        assert!(matches!(axes[0].get("minimum"), Some(Native::I32(0))));
        assert!(matches!(axes[0].get("maximum"), Some(Native::I32(1919))));
        assert!(matches!(
            axes[0].get("resolution_per_mm"),
            Some(Native::I32(4))
        ));
    }

    #[test]
    fn the_end_of_the_device_holds_its_first_and_last_event_and_when_it_was_let_go() {
        let report = Report::DeviceDestroyed {
            at_ns: 2_000_300_000,
            first_event_ns: Some(1_500_000_000),
            last_event_ns: Some(1_750_000_000),
            destroy_requested_ns: Some(2_000_000_000),
            frames_written: 22,
        };
        let record = record_of(report, &typing(), 2_100_000_000)
            .unwrap()
            .unwrap();
        assert_eq!(record.member, "device_destroyed");
        let at = |role: &str| record.stamp(role).map(|stamp| stamp.value_ns);
        assert_eq!(at("first_event"), Some(1_500_000_000));
        assert_eq!(at("last_event"), Some(1_750_000_000));
        assert_eq!(at("destroy_requested"), Some(2_000_000_000));
        assert_eq!(at("destroyed"), Some(2_000_300_000));
        assert_eq!(
            record.field("frames_written").and_then(Native::as_u64),
            Some(22)
        );
        assert_eq!(
            record
                .field("kept_after_last_event_ns")
                .and_then(Native::as_u64),
            Some(250_000_000)
        );

        // A device that was written nothing has no first and no last event,
        // and says so by their absence.
        let nothing = Report::DeviceDestroyed {
            at_ns: 9,
            first_event_ns: None,
            last_event_ns: None,
            destroy_requested_ns: Some(8),
            frames_written: 0,
        };
        let record = record_of(nothing, &typing(), 10).unwrap().unwrap();
        assert!(record.stamp("first_event").is_none() && record.stamp("last_event").is_none());
        assert!(matches!(
            record.field("kept_after_last_event_ns"),
            Some(Native::Null)
        ));
        assert_eq!(record.stamps.len(), 2);
    }

    fn position_axes() -> Vec<protocol::Axis> {
        [("ABS_MT_POSITION_X", 1919), ("ABS_MT_POSITION_Y", 1079)]
            .into_iter()
            .map(|(name, maximum)| protocol::Axis {
                name: name.to_owned(),
                minimum: 0,
                maximum,
                resolution: 4,
            })
            .collect()
    }

    #[test]
    fn a_touchs_positions_are_recorded_against_the_range_the_device_advertised() {
        use crate::drive::vocabulary::Point;
        let extent = Extent {
            width: 1920,
            height: 1080,
        };
        let drag = Injection::of(
            Action::Touch(Touch::Drag {
                from: Point { x: 480, y: 270 },
                to: Point { x: 960, y: 540 },
                motions: 4,
                step_ms: 10,
            }),
            extent,
        );
        let record = touch_mapping_record(&drag, &position_axes(), 77).unwrap();
        assert_eq!(record.member, "touch_mapping");
        assert_eq!(record.mechanism_id, "inject-kernel");
        assert!(matches!(
            record.payload.at(&["advertised_x", "maximum"]),
            Some(Native::I32(1919))
        ));
        assert!(matches!(
            record.payload.at(&["advertised_y", "resolution_per_mm"]),
            Some(Native::I32(4))
        ));
        let positions = record.field("positions").and_then(Native::as_list).unwrap();
        assert_eq!(positions.len(), 2);
        assert_eq!(
            positions[0].get("which").and_then(Native::as_str),
            Some("down")
        );
        assert_eq!(
            positions[1].get("which").and_then(Native::as_str),
            Some("up")
        );
        assert_eq!(
            positions[0].get("axis_x").and_then(Native::as_u64),
            Some(480)
        );
        assert!(
            matches!(positions[0].get("x_share"), Some(Native::F64(share)) if (*share - 0.25).abs() < 1e-9)
        );
        assert!(
            matches!(positions[1].get("y_share"), Some(Native::F64(share)) if (*share - 0.5).abs() < 1e-9)
        );
        // Nothing on this route says which output that is on.
        assert!(
            record
                .field("output")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("names no output"))
        );

        // A tap has one position, and an action that is no touch no record.
        let tap = Injection::of(
            Action::Touch(Touch::Tap {
                at: Point { x: 1, y: 2 },
            }),
            extent,
        );
        let record = touch_mapping_record(&tap, &[], 1).unwrap();
        assert_eq!(
            record
                .field("positions")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(1)
        );
        // A helper that reported no axes leaves the range not read.
        assert!(
            record
                .field("advertised_x")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(touch_mapping_record(&typing(), &position_axes(), 1).is_none());
    }

    #[test]
    fn each_way_the_helper_ends_early_is_a_fault_of_its_own_kind() {
        let kind_of = |report: Report| record_of(report, &typing(), 1).unwrap_err().kind;
        let message = || "said the helper".to_owned();
        assert_eq!(
            kind_of(Report::Refused { message: message() }),
            FaultKind::Refused
        );
        assert_eq!(
            kind_of(Report::NotAvailable { message: message() }),
            FaultKind::NotAvailable
        );
        assert_eq!(
            kind_of(Report::Failed { message: message() }),
            FaultKind::Failed
        );
        assert_eq!(
            kind_of(Report::Usage { message: message() }),
            FaultKind::Failed
        );

        // And an exit code with no report says the same.
        assert_eq!(fault_of_exit(Some(3), "").kind, FaultKind::Refused);
        assert_eq!(fault_of_exit(Some(4), "").kind, FaultKind::NotAvailable);
        assert_eq!(fault_of_exit(Some(1), "boom\n").kind, FaultKind::Failed);
        assert!(fault_of_exit(Some(1), "boom\n").message.ends_with(": boom"));
        assert_eq!(fault_of_exit(None, "").kind, FaultKind::Failed);
    }

    #[test]
    fn the_helper_is_looked_for_beside_dsido_unless_it_is_named() {
        let named = PathBuf::from("/opt/tools/dsido-uinput");
        assert_eq!(helper_path(Some(&named)).unwrap(), named);
        let beside = helper_path(None).unwrap();
        assert_eq!(beside.file_name().unwrap(), HELPER_NAME);
        assert!(beside.is_absolute());
    }

    #[test]
    fn the_route_needs_privilege_and_the_keymap_is_said_to_be_unread() {
        let gates = KERNEL.descriptor().gates;
        assert!(gates.needs_privilege && gates.side_effects && !gates.permission_dialog);
        let keymap = keymap_record(1);
        assert!(keymap.field("layout").unwrap().why_not_read().is_some());

        let started = helper_started_record(
            &HelperStart {
                helper: None,
                elevate_with: Some("sudo".to_owned()),
                settle_ms: 500,
                settle_after_ms: SETTLE_AFTER_MS,
            },
            3,
        );
        assert_eq!(
            started.field("settle_after_ms").and_then(Native::as_u64),
            Some(250)
        );
        assert_eq!(
            started.field("started_with").and_then(Native::as_str),
            Some("sudo")
        );
        assert_eq!(started.stamp("requested").unwrap().value_ns, 3);
    }
}
