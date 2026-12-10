//! Faithful `wlr-screencopy` dissector (`zwlr_screencopy_manager_v1`).
//!
//! The capture protocol of wlroots compositors, and the only one on those
//! that do not offer ext-image-copy-capture yet: Sway 1.9 is one. Its records
//! have the shape the ext-image-copy dissector's have, so one lens times both
//! (`crate::lens::frame_timing`): the instrument's request for a frame, that
//! frame's events under the frame's serial as their batch, and `ready` or
//! `failed`.
//!
//! The protocol differs in three ways, and the records keep each as it is.
//! There is no session: Every frame is its own object, asked for with
//! `capture_output`, and the compositor describes the buffer it wants anew for
//! each. The copy is a second request, `copy` or `copy_with_damage`, sent once
//! the buffer is known. And the frame's presentation time is carried by the
//! `ready` event, which therefore has two stamps: the compositor's time and
//! the instrument's arrival time, on two clocks that are never combined.

use std::fs::File;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use tracing::debug;
use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

use super::buffer_kind::BufferKind;
use super::marker_read::{self, Geometry, PoolReader};
use super::outputs::{
    self, CapturePlan, OutputMember, SeenOutput, observed, output_member_record, outputs_to_capture,
};
use crate::capture::Gates;
use crate::cli::RequestedWindow;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Correlation, Initiative, Kind, Native, Phase, Record, Resource};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::{Fault, wayland};

const MECHANISM: (&str, &str) = ("wlr-screencopy", "capture.wlr_screencopy");

/// `copy_with_damage` and the `damage` event arrived in this version.
const DAMAGE_SINCE: u32 = 2;

/// `linux_dmabuf` and `buffer_done` arrived in this version. Before it, the
/// `buffer` event is all a compositor says about the buffer.
const BUFFER_DONE_SINCE: u32 = 3;

// ── Native members (decoupled from wayland-client types, so testable) ──────

/// An event of one frame, lifted out of the wire enum.
#[derive(Debug, Clone)]
pub(crate) enum FrameMember {
    Buffer {
        format: String,
        width: u32,
        height: u32,
        stride: u32,
    },
    LinuxDmabuf {
        fourcc: u32,
        width: u32,
        height: u32,
    },
    BufferDone,
    Flags {
        flags: String,
    },
    Damage {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    Ready {
        tv_sec_hi: u32,
        tv_sec_lo: u32,
        tv_nsec: u32,
    },
    Failed,
}

/// Something the instrument asked for.
#[derive(Debug, Clone)]
pub(crate) enum InstrumentOp {
    /// The request for one frame of an output. A frame's time is counted from
    /// here, since this is where the instrument starts asking for it.
    CaptureOutput {
        output_global: u32,
        output_name: Option<String>,
        overlay_cursor: bool,
    },
    /// The buffer the frames are copied into, which the instrument made.
    CreateBuffer {
        kind: BufferKind,
        width: u32,
        height: u32,
        stride: u32,
        format: String,
        /// The bytes the buffer was made over.
        size: u64,
    },
    /// The copy request, sent once the compositor has described the buffer,
    /// and the kind of buffer it names.
    Copy { with_damage: bool, into: BufferKind },
}

// ── Pure dissection: native member → faithful Record ───────────────────────

fn frame_resource(serial: u64, phase: Phase) -> Resource {
    Resource {
        kind: "frame".to_owned(),
        id: serial,
        phase,
    }
}

/// Map one frame event to its record.
#[must_use]
pub(crate) fn frame_member_record(m: &FrameMember, serial: u64, arrival_ns: u64) -> Record {
    let size = |width: u32, height: u32| {
        [
            ("width".to_owned(), Native::U32(width)),
            ("height".to_owned(), Native::U32(height)),
        ]
    };
    let mut stamps = vec![observed(arrival_ns)];
    let (member, fields): (&str, Vec<(String, Native)>) = match m {
        FrameMember::Buffer {
            format,
            width,
            height,
            stride,
        } => {
            let mut fields = vec![("format".to_owned(), Native::Str(format.clone()))];
            fields.extend(size(*width, *height));
            fields.push(("stride".to_owned(), Native::U32(*stride)));
            ("buffer", fields)
        }
        FrameMember::LinuxDmabuf {
            fourcc,
            width,
            height,
        } => {
            let mut fields = vec![("fourcc".to_owned(), Native::U32(*fourcc))];
            fields.extend(size(*width, *height));
            ("linux_dmabuf", fields)
        }
        FrameMember::BufferDone => ("buffer_done", Vec::new()),
        FrameMember::Flags { flags } => (
            "flags",
            vec![("flags".to_owned(), Native::Str(flags.clone()))],
        ),
        FrameMember::Damage {
            x,
            y,
            width,
            height,
        } => {
            let mut fields = vec![
                ("x".to_owned(), Native::U32(*x)),
                ("y".to_owned(), Native::U32(*y)),
            ];
            fields.extend(size(*width, *height));
            ("damage", fields)
        }
        FrameMember::Ready {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
        } => {
            // The compositor's clock, which shares units with the
            // instrument's and nothing else. A time of all zeros is the
            // compositor not having one, and is given no stamp.
            let secs = (u64::from(*tv_sec_hi) << 32) | u64::from(*tv_sec_lo);
            let presented_ns = secs
                .saturating_mul(1_000_000_000)
                .saturating_add(u64::from(*tv_nsec));
            if presented_ns > 0 {
                stamps.push(Stamp {
                    clock: ClockSource::CompositorMonotonic,
                    value_ns: presented_ns,
                    role: "presentation".to_owned(),
                });
            }
            (
                "ready",
                vec![
                    ("tv_sec_hi".to_owned(), Native::U32(*tv_sec_hi)),
                    ("tv_sec_lo".to_owned(), Native::U32(*tv_sec_lo)),
                    ("tv_nsec".to_owned(), Native::U32(*tv_nsec)),
                ],
            )
        }
        FrameMember::Failed => ("failed", Vec::new()),
    };
    Record {
        mechanism_id: MECHANISM.0.into(),
        finding_prefix: MECHANISM.1.into(),
        member: member.to_owned(),
        kind: Kind::Event,
        stamps,
        instrument_arrival_ns: arrival_ns,
        batch_ref: Some(serial),
        correlation: Some(Correlation::Id(serial)),
        resource: Some(frame_resource(serial, Phase::Updated)),
        payload: Native::Map(fields),
    }
}

/// Map one instrument operation to a record. The two requests of a frame
/// belong to its batch; the buffer belongs to no frame.
#[must_use]
pub(crate) fn instrument_op_record(
    op: &InstrumentOp,
    frame_serial: Option<u64>,
    arrival_ns: u64,
) -> Record {
    let (member, payload, phase) = match op {
        InstrumentOp::CaptureOutput {
            output_global,
            output_name,
            overlay_cursor,
        } => (
            "capture_output",
            vec![
                ("output_global".to_owned(), Native::U32(*output_global)),
                (
                    "output_name".to_owned(),
                    output_name.as_ref().map_or_else(
                        || Native::not_read("the output sent no name event"),
                        |name| Native::Str(name.clone()),
                    ),
                ),
                ("overlay_cursor".to_owned(), Native::Bool(*overlay_cursor)),
            ],
            Phase::Created,
        ),
        InstrumentOp::CreateBuffer {
            kind,
            width,
            height,
            stride,
            format,
            size,
        } => (
            "create_buffer",
            vec![
                kind.field(),
                ("width".to_owned(), Native::U32(*width)),
                ("height".to_owned(), Native::U32(*height)),
                ("stride".to_owned(), Native::U32(*stride)),
                ("format".to_owned(), Native::Str(format.clone())),
                ("size".to_owned(), Native::U64(*size)),
            ],
            Phase::Updated,
        ),
        InstrumentOp::Copy { with_damage, into } => (
            if *with_damage {
                "copy_with_damage"
            } else {
                "copy"
            },
            vec![into.field()],
            Phase::Updated,
        ),
    };
    Record {
        mechanism_id: MECHANISM.0.into(),
        finding_prefix: MECHANISM.1.into(),
        member: member.to_owned(),
        kind: Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        stamps: vec![Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: arrival_ns,
            role: "requested".to_owned(),
        }],
        instrument_arrival_ns: arrival_ns,
        batch_ref: frame_serial,
        correlation: frame_serial.map(Correlation::Id),
        resource: frame_serial.map(|serial| frame_resource(serial, phase)),
        payload: Native::Map(payload),
    }
}

/// Which copy request a frame gets.
///
/// `copy_with_damage` makes the compositor wait until the output has changed
/// and say what changed, which is what a client that follows the screen wants
/// and is what the ext-image-copy dissector's frames do after the first. The
/// first frame is asked for with plain `copy`, which answers at once, so that
/// an idle screen still yields a frame. A manager below version 2 has only
/// `copy`.
fn copies_with_damage(frame_serial: u64, manager_version: u32) -> bool {
    frame_serial > 0 && manager_version >= DAMAGE_SINCE
}

// ── Live Wayland state ─────────────────────────────────────────────────────

/// The buffer a compositor asked for, for one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BufferSpec {
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
}

struct ScreencopyState {
    outputs: Vec<SeenOutput>,
    manager_version: u32,
    frame_serial: u64,
    /// The shared-memory buffer the compositor described for this frame.
    wanted: Option<BufferSpec>,
    /// The compositor has finished describing buffers for this frame.
    described: bool,
    frame_done: bool,
    /// The frame that is done ended with `ready`, so its buffer holds it.
    frame_ready: bool,
    records: Vec<Record>,
}

impl ScreencopyState {
    fn begin_frame(&mut self) {
        self.wanted = None;
        self.described = false;
        self.frame_done = false;
        self.frame_ready = false;
    }
}

impl Dispatch<WlOutput, u32> for ScreencopyState {
    fn event(
        state: &mut Self,
        _proxy: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        let member = match event {
            wl_output::Event::Name { name } => {
                if let Some(seen) = state.outputs.iter_mut().find(|o| o.global == *global) {
                    seen.name = Some(name.clone());
                }
                OutputMember::Name { name }
            }
            wl_output::Event::Description { description } => {
                OutputMember::Description { description }
            }
            _ => return,
        };
        state
            .records
            .push(output_member_record(MECHANISM, &member, *global, arrival));
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for ScreencopyState {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        let member = match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let WEnum::Value(known) = format {
                    state.wanted = Some(BufferSpec {
                        format: known,
                        width,
                        height,
                        stride,
                    });
                }
                if state.manager_version < BUFFER_DONE_SINCE {
                    state.described = true;
                }
                FrameMember::Buffer {
                    format: match format {
                        WEnum::Value(known) => format!("{known:?}"),
                        WEnum::Unknown(raw) => format!("unknown format {raw:#x}"),
                    },
                    width,
                    height,
                    stride,
                }
            }
            zwlr_screencopy_frame_v1::Event::LinuxDmabuf {
                format,
                width,
                height,
            } => FrameMember::LinuxDmabuf {
                fourcc: format,
                width,
                height,
            },
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                state.described = true;
                FrameMember::BufferDone
            }
            zwlr_screencopy_frame_v1::Event::Flags { flags } => FrameMember::Flags {
                flags: format!("{flags:?}"),
            },
            zwlr_screencopy_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => FrameMember::Damage {
                x,
                y,
                width,
                height,
            },
            zwlr_screencopy_frame_v1::Event::Ready {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                state.frame_done = true;
                state.frame_ready = true;
                FrameMember::Ready {
                    tv_sec_hi,
                    tv_sec_lo,
                    tv_nsec,
                }
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                state.frame_done = true;
                FrameMember::Failed
            }
            _ => return,
        };
        state
            .records
            .push(frame_member_record(&member, state.frame_serial, arrival));
    }
}

delegate_noop!(ScreencopyState: ignore WlShm);
delegate_noop!(ScreencopyState: ignore WlShmPool);
delegate_noop!(ScreencopyState: ignore WlBuffer);
delegate_noop!(ScreencopyState: ignore ZwlrScreencopyManagerV1);

impl Dispatch<WlRegistry, GlobalListContents> for ScreencopyState {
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

// ── Dissector impl + entry point ───────────────────────────────────────────

struct ScreencopyDissector {
    descriptor: Descriptor,
    plan: CapturePlan,
}

#[async_trait::async_trait(?Send)]
impl Dissector for ScreencopyDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    /// The frame loop blocks on the display socket, so it runs on a blocking
    /// task, as the ext-image-copy dissector's does.
    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let plan = self.plan.clone();
        tokio::task::spawn_blocking(move || run_observe(&plan))
            .await
            .map_err(|e| Fault::failed(format!("the capture task did not finish: {e}")))?
    }
}

pub(crate) fn dissector_for(plan: CapturePlan) -> Box<dyn Dissector> {
    Box::new(ScreencopyDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "capture",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
        plan,
    })
}

/// The dissector as `observe` runs it: three frames of the first output, two
/// seconds at most.
pub(crate) fn dissector(window: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    dissector_for(CapturePlan::unattended(window))
}

/// A shared-memory buffer of the size and format a compositor asked for.
struct ShmBuffer {
    spec: BufferSpec,
    buffer: WlBuffer,
    /// The bytes of the pool the buffer was made over.
    size: u64,
    /// The memory behind the buffer. It has to outlive the pool's use of it,
    /// and is what the buffer's pixels are read back through.
    backing: File,
}

#[expect(
    clippy::cast_possible_wrap,
    reason = "Wayland takes buffer sizes as i32, and these are screen dimensions"
)]
fn allocate(
    shm: &WlShm,
    spec: &BufferSpec,
    qh: &QueueHandle<ScreencopyState>,
) -> Result<ShmBuffer> {
    let size = u64::from(spec.stride) * u64::from(spec.height);
    let backing = tempfile::tempfile().context("creating the file behind the capture buffer")?;
    backing.set_len(size)?;
    let pool = shm.create_pool(backing.as_fd(), size as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        spec.width as i32,
        spec.height as i32,
        spec.stride as i32,
        spec.format,
        qh,
        (),
    );
    Ok(ShmBuffer {
        spec: spec.clone(),
        buffer,
        size,
        backing,
    })
}

fn run_observe(plan: &CapturePlan) -> Result<Vec<Record>, FellShort> {
    let mut state = ScreencopyState {
        outputs: Vec::new(),
        manager_version: 0,
        frame_serial: 0,
        wanted: None,
        described: false,
        frame_done: false,
        frame_ready: false,
        records: Vec::new(),
    };
    // A frame loop that ends in a fault after frames were recorded hands
    // those frames back with the fault: What was captured until then was
    // captured.
    match capture_frames(plan, &mut state) {
        Ok(()) => Ok(state.records),
        Err(error) => Err(FellShort::after(state.records, Fault::of_error(&error))),
    }
}

/// The reader of the frames' pixels, when the plan asks for one, with the
/// record that says pixel reading is on.
fn marker_reader(plan: &CapturePlan, state: &mut ScreencopyState) -> Option<PoolReader> {
    let reader = plan.read_markers.then(PoolReader::default)?;
    state.records.push(marker_read::statement_record(
        MECHANISM,
        marker_read::OWN_POOL,
        timing::monotonic_now_ns(),
    ));
    Some(reader)
}

/// Look for a marker in the frame that just ended, when it ended with its
/// pixels in the buffer. The buffer is the instrument's own pool, and is
/// read back through the file the pool was made over. The frame's ready
/// event was stamped before this, and the next request waits for it: What it
/// costs is in the record.
fn look_at_frame(
    reader: &mut PoolReader,
    buffer: &ShmBuffer,
    serial: u64,
    state: &mut ScreencopyState,
) {
    if !state.frame_ready {
        return;
    }
    let geometry = Geometry {
        width: buffer.spec.width,
        height: buffer.spec.height,
        stride: buffer.spec.stride,
        format: format!("{:?}", buffer.spec.format),
    };
    let looked = reader.look(&buffer.backing, &geometry);
    state.records.push(marker_read::record(
        MECHANISM,
        &looked,
        marker_read::OWN_POOL,
        serial,
        Some(frame_resource(serial, Phase::Updated)),
    ));
}

/// The frame loop, recording into `state`.
fn capture_frames(plan: &CapturePlan, state: &mut ScreencopyState) -> Result<()> {
    let mut display = wayland::connect::<ScreencopyState>()?;

    let shm: WlShm = display.bind(1..=1, ())?;
    let manager: ZwlrScreencopyManagerV1 = display.bind(1..=3, ())?;

    // Every output is bound, because an output tells its name only to a
    // client that has bound it.
    let outputs = outputs::bind_every_output(&display);
    state.outputs = outputs
        .iter()
        .map(|(global, _)| SeenOutput {
            global: *global,
            name: None,
        })
        .collect();
    state.manager_version = manager.version();
    let unanswered =
        display.roundtrip_within(state, "the names of the outputs", || plan.window.is_cut())?;
    if let Some(unanswered) = unanswered {
        state
            .records
            .push(unanswered.record(MECHANISM, timing::monotonic_now_ns()));
        return Err(unanswered.fault().into());
    }

    let chosen: Vec<SeenOutput> = outputs_to_capture(&state.outputs, plan)?
        .into_iter()
        .cloned()
        .collect();
    let mut reader = marker_reader(plan, state);
    let mut held: Option<ShmBuffer> = None;
    for output in &chosen {
        if plan.window.is_cut() {
            break;
        }
        let target_output = outputs
            .iter()
            .find(|(global, _)| *global == output.global)
            .map(|(_, proxy)| proxy)
            .context("the chosen output is not among the bound ones")?;
        let on = Target {
            output,
            proxy: target_output,
        };
        capture_output(
            plan,
            state,
            &mut display,
            (&shm, &manager),
            &on,
            &mut held,
            &mut reader,
        )?;
    }

    debug!(records = state.records.len(), "Capture complete");
    Ok(())
}

/// The output a run of frames is taken from.
struct Target<'a> {
    output: &'a SeenOutput,
    proxy: &'a WlOutput,
}

/// The frames of one output, for the plan's duration and up to its frame
/// limit. A frame's number goes on counting from one output to the next, so
/// that no two frames of a capture share one.
fn capture_output(
    plan: &CapturePlan,
    state: &mut ScreencopyState,
    display: &mut wayland::Session<ScreencopyState>,
    (shm, manager): (&WlShm, &ZwlrScreencopyManagerV1),
    on: &Target<'_>,
    held: &mut Option<ShmBuffer>,
    reader: &mut Option<PoolReader>,
) -> Result<()> {
    let qh = display.handle();
    let (chosen, target_output) = (on.output, on.proxy);
    let _open = plan.window.open(plan.duration);
    let deadline = Instant::now() + plan.duration;
    let first = state.frame_serial;

    while plan.goes_on(deadline, state.frame_serial - first) {
        let serial = state.frame_serial;
        state.begin_frame();
        // Stamped before the request leaves, so the request-to-ready time
        // includes the instrument's own flush.
        state.records.push(instrument_op_record(
            &InstrumentOp::CaptureOutput {
                output_global: chosen.global,
                output_name: chosen.name.clone(),
                overlay_cursor: false,
            },
            Some(serial),
            timing::monotonic_now_ns(),
        ));
        let frame = manager.capture_output(0, target_output, &qh, ());
        display.conn.flush()?;
        display.dispatch_until(state, deadline, |s| {
            s.described || s.frame_done || plan.window.is_cut()
        })?;

        if state.described && !state.frame_done {
            let Some(wanted) = state.wanted.clone() else {
                bail!(
                    "the compositor described no shared-memory buffer for the frame, and the \
                     instrument has no other kind"
                );
            };
            // A buffer is kept from frame to frame and replaced when the
            // compositor asks for a different one, as after a mode change.
            if held.as_ref().is_none_or(|have| have.spec != wanted) {
                let made = allocate(shm, &wanted, &qh)?;
                let size = made.size;
                *held = Some(made);
                state.records.push(instrument_op_record(
                    &InstrumentOp::CreateBuffer {
                        kind: BufferKind::Shm,
                        size,
                        width: wanted.width,
                        height: wanted.height,
                        stride: wanted.stride,
                        format: format!("{:?}", wanted.format),
                    },
                    None,
                    timing::monotonic_now_ns(),
                ));
            }
            let buffer = &held.as_ref().context("no capture buffer")?.buffer;
            let with_damage = copies_with_damage(serial, state.manager_version);
            state.records.push(instrument_op_record(
                &InstrumentOp::Copy {
                    with_damage,
                    into: BufferKind::Shm,
                },
                Some(serial),
                timing::monotonic_now_ns(),
            ));
            if with_damage {
                frame.copy_with_damage(buffer);
            } else {
                frame.copy(buffer);
            }
            display.conn.flush()?;
            display.dispatch_until(state, deadline, |s| s.frame_done || plan.window.is_cut())?;
        }

        if let (Some(reader), Some(buffer)) = (reader.as_mut(), held.as_ref()) {
            look_at_frame(reader, buffer, serial, state);
        }

        frame.destroy();
        state.frame_serial += 1;
        // The frame is whole: A long run writes it out here.
        plan.window.spill(&mut state.records);
    }
    Ok(())
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens::frame_timing::{self, WLR_SCREENCOPY};

    #[test]
    fn ready_carries_the_compositors_time_and_the_instruments_on_two_clocks() {
        // 5 seconds and 123 ns, in the split form the protocol uses.
        let ready = frame_member_record(
            &FrameMember::Ready {
                tv_sec_hi: 0,
                tv_sec_lo: 5,
                tv_nsec: 123,
            },
            7,
            2_000,
        );
        assert_eq!(ready.member, "ready");
        assert_eq!(ready.mechanism_id, "wlr-screencopy");
        assert_eq!(ready.batch_ref, Some(7));
        assert_eq!(ready.instrument_arrival_ns, 2_000);

        let observed = ready.stamp("observed").unwrap();
        assert_eq!(observed.clock, ClockSource::InstrumentArrival);
        assert_eq!(observed.value_ns, 2_000);
        let presented = ready.stamp("presentation").unwrap();
        assert_eq!(presented.clock, ClockSource::CompositorMonotonic);
        assert_eq!(presented.value_ns, 5_000_000_123);
        // The fields are kept as sent, beside the stamp made from them.
        assert!(matches!(ready.field("tv_sec_lo"), Some(Native::U32(5))));
        assert!(matches!(ready.field("tv_nsec"), Some(Native::U32(123))));
    }

    #[test]
    fn a_ready_event_with_no_time_gets_no_presentation_stamp() {
        let ready = frame_member_record(
            &FrameMember::Ready {
                tv_sec_hi: 0,
                tv_sec_lo: 0,
                tv_nsec: 0,
            },
            0,
            10,
        );
        assert!(ready.stamp("presentation").is_none());
        assert_eq!(ready.stamps.len(), 1);
        assert!(matches!(ready.field("tv_nsec"), Some(Native::U32(0))));
    }

    #[test]
    fn the_buffer_events_are_recorded_as_sent() {
        let buffer = frame_member_record(
            &FrameMember::Buffer {
                format: "Xrgb8888".to_owned(),
                width: 1920,
                height: 1080,
                stride: 7680,
            },
            0,
            1,
        );
        assert_eq!(buffer.member, "buffer");
        assert_eq!(
            buffer.field("format").and_then(Native::as_str),
            Some("Xrgb8888")
        );
        assert!(matches!(buffer.field("stride"), Some(Native::U32(7680))));

        let dmabuf = frame_member_record(
            &FrameMember::LinuxDmabuf {
                fourcc: 0x3432_5258,
                width: 1920,
                height: 1080,
            },
            0,
            2,
        );
        assert_eq!(dmabuf.member, "linux_dmabuf");
        assert!(matches!(
            dmabuf.field("fourcc"),
            Some(Native::U32(0x3432_5258))
        ));
        assert_eq!(
            frame_member_record(&FrameMember::BufferDone, 0, 3).member,
            "buffer_done"
        );
        assert_eq!(
            frame_member_record(&FrameMember::Failed, 0, 4).member,
            "failed"
        );
    }

    #[test]
    fn the_requests_of_a_frame_are_operations_in_its_batch() {
        let request = instrument_op_record(
            &InstrumentOp::CaptureOutput {
                output_global: 61,
                output_name: None,
                overlay_cursor: false,
            },
            Some(4),
            1_500,
        );
        assert_eq!(request.member, "capture_output");
        assert!(matches!(request.kind, Kind::Op { .. }));
        assert_eq!(request.batch_ref, Some(4));
        assert_eq!(request.stamp("requested").map(|s| s.value_ns), Some(1_500));
        // An output that gave no name is recorded as not read, not as empty.
        assert!(
            request
                .field("output_name")
                .and_then(Native::why_not_read)
                .is_some()
        );

        let copy = instrument_op_record(
            &InstrumentOp::Copy {
                with_damage: false,
                into: BufferKind::Shm,
            },
            Some(4),
            1,
        );
        assert_eq!(copy.member, "copy");
        assert_eq!(copy.batch_ref, Some(4));
        let damaged = instrument_op_record(
            &InstrumentOp::Copy {
                with_damage: true,
                into: BufferKind::Shm,
            },
            Some(5),
            1,
        );
        assert_eq!(damaged.member, "copy_with_damage");
        // Each copy request says which kind of buffer it names.
        for request in [&copy, &damaged] {
            assert_eq!(
                request.field("buffer_kind").and_then(Native::as_str),
                Some("shm")
            );
        }

        let buffer = instrument_op_record(
            &InstrumentOp::CreateBuffer {
                kind: BufferKind::Shm,
                width: 2,
                height: 2,
                stride: 8,
                format: "Xrgb8888".to_owned(),
                size: 16,
            },
            None,
            1,
        );
        assert_eq!(buffer.batch_ref, None);
        assert!(buffer.resource.is_none());
        assert_eq!(
            buffer.field("buffer_kind").and_then(Native::as_str),
            Some("shm")
        );
        assert_eq!(buffer.field("size").and_then(Native::as_u64), Some(16));
    }

    #[test]
    fn the_first_frame_is_copied_at_once_and_later_ones_wait_for_damage() {
        assert!(!copies_with_damage(0, 3));
        assert!(copies_with_damage(1, 3));
        assert!(copies_with_damage(1, 2));
        // Version 1 of the manager has no copy_with_damage.
        assert!(!copies_with_damage(1, 1));
    }

    /// One whole frame as the dissector records it.
    fn frame(serial: u64, requested_ns: u64, ready_ns: u64, presented_s: u32) -> Vec<Record> {
        let request = InstrumentOp::CaptureOutput {
            output_global: 61,
            output_name: Some("DP-1".to_owned()),
            overlay_cursor: false,
        };
        let buffer = FrameMember::Buffer {
            format: "Xrgb8888".to_owned(),
            width: 1920,
            height: 1080,
            stride: 7680,
        };
        let mut records = vec![
            instrument_op_record(&request, Some(serial), requested_ns),
            frame_member_record(&buffer, serial, requested_ns + 100),
            frame_member_record(&FrameMember::BufferDone, serial, requested_ns + 110),
            instrument_op_record(
                &InstrumentOp::Copy {
                    with_damage: serial > 0,
                    into: BufferKind::Shm,
                },
                Some(serial),
                requested_ns + 200,
            ),
        ];
        if serial > 0 {
            records.push(frame_member_record(
                &FrameMember::Damage {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 50,
                },
                serial,
                ready_ns - 1,
            ));
        }
        records.push(frame_member_record(
            &FrameMember::Ready {
                tv_sec_hi: 0,
                tv_sec_lo: presented_s,
                tv_nsec: 0,
            },
            serial,
            ready_ns,
        ));
        records
    }

    #[test]
    fn the_frame_lens_times_these_records_as_it_times_the_other_protocols() {
        let mut records = frame(0, 1_000_000, 17_000_000, 100);
        records.insert(
            1,
            instrument_op_record(
                &InstrumentOp::CreateBuffer {
                    kind: BufferKind::Shm,
                    width: 1920,
                    height: 1080,
                    stride: 7680,
                    format: "Xrgb8888".to_owned(),
                    size: 8_294_400,
                },
                None,
                1_000_150,
            ),
        );
        records.extend(frame(1, 18_000_000, 34_000_000, 101));
        records.extend(frame(2, 35_000_000, 52_000_000, 102));

        let timing = frame_timing::summarize(&records, &WLR_SCREENCOPY);
        assert_eq!(timing.protocol, "wlr-screencopy");
        assert_eq!(timing.output_name.as_deref(), Some("DP-1"));
        assert_eq!(timing.output_global, Some(61));
        assert_eq!(
            timing.buffer.as_ref().map(|b| (b.width, b.height)),
            Some((1920, 1080))
        );
        assert_eq!(
            (
                timing.frames_requested,
                timing.frames_ready,
                timing.frames_failed
            ),
            (3, 3, 0)
        );
        // From capture_output to ready, on the instrument's clock.
        let request_to_ready = timing.request_to_ready.unwrap();
        assert_eq!(request_to_ready.count, 3);
        assert_eq!(request_to_ready.min_ns, 16_000_000);
        assert_eq!(request_to_ready.max_ns, 17_000_000);
        assert_eq!(timing.ready_interval.distribution.unwrap().count, 2);
        // From the ready events' own times, on the compositor's clock.
        let presented = timing.presentation_interval.distribution.unwrap();
        assert_eq!(presented.count, 2);
        assert_eq!(presented.median_ns, 1_000_000_000);
        // Two of three frames came with a damage rectangle of 100 by 50.
        assert!((timing.mean_damage_area_px.unwrap() - 10_000.0 / 3.0).abs() < 1e-6);

        // The other protocol's lens finds no frame of its own in these.
        let other = frame_timing::summarize(&records, &frame_timing::EXT_IMAGE_COPY);
        assert_eq!(other.frames_requested, 0);
        assert_eq!(other.output_global, None);
    }

    #[test]
    fn a_failed_frame_is_counted_and_has_no_ready_time() {
        let request = InstrumentOp::CaptureOutput {
            output_global: 61,
            output_name: Some("DP-1".to_owned()),
            overlay_cursor: false,
        };
        let records = vec![
            instrument_op_record(&request, Some(0), 10),
            frame_member_record(&FrameMember::Failed, 0, 20),
        ];
        let timing = frame_timing::summarize(&records, &WLR_SCREENCOPY);
        assert_eq!(
            (
                timing.frames_requested,
                timing.frames_ready,
                timing.frames_failed
            ),
            (1, 0, 1)
        );
        assert!(timing.request_to_ready.is_none());
    }
}
