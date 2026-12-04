//! The `PipeWire` client that reads a screen cast's streams.
//!
//! The portal hands out a connection to `PipeWire` on which the session's
//! streams are nodes. This connects to it, makes one stream per node, says
//! which formats it accepts, and then records what happens: Each change of
//! state, each parameter the stream settles on, and each buffer, with the
//! time the instrument dequeued it. It also binds each node and asks it for
//! the formats it enumerates, which are the ones the compositor offers.
//!
//! The instrument reads a buffer's description and nothing else, unless it
//! was asked to read markers. The stream is then connected without
//! `MAP_BUFFERS`, so no buffer is mapped into this process, and no pixel is
//! read. A buffer goes back to the producer as soon as its description has
//! been copied, inside the same `process` event, so the instrument holds
//! none of the producer's pool.
//!
//! Asked to read markers, the stream is connected with `MAP_BUFFERS`, and
//! each buffer's first data block is searched for a screen marker where the
//! client library mapped it, through the slice the library's safe interface
//! hands out. A DMA-BUF the library did not map, which is what it leaves one
//! its producer did not mark mappable, is read through the helper crate
//! `lamco-dmabuf-read` when the stream's format is fixed on the linear
//! modifier: The helper maps it read-only, copies the rows asked for between
//! two `DMA_BUF_IOCTL_SYNC` calls, and unmaps, and the copy is searched and
//! dropped. `--no-dmabuf-map` turns that off. Every other block the library
//! did not map is recorded as not read, with the data flags it came with,
//! and so is one the helper refused, with the helper's reason. A DMA-BUF of
//! a stream whose format is fixed on a modifier other than the linear one is
//! not searched, mapped or not: Its memory is not rows of pixels.
//! Nothing is mapped by this crate, which forbids `unsafe`, and no pixel is
//! kept. The search runs inside the `process` event, after the buffer's
//! arrival was stamped and before it goes back, so a buffer is held for as
//! long as the search of it takes, which its `marker_read` record gives.
//!
//! The helper is given the buffer's descriptor for the length of one copy
//! inside that event and no longer. `Data::fd` hands out a number. The
//! helper's `with_descriptor_of` takes it with the size the same data block
//! reports, against a borrow of that block, holds it to being a DMA-BUF no
//! smaller than that size, and lends it to a closure that can only have
//! rows copied: No descriptor comes back to this crate. The client library
//! owns the descriptor and closes it only when it removes the buffer from
//! the stream, which happens on the loop's thread, the one the event runs
//! on.
//!
//! Which DRM format modifiers a stream offers with its DMA-BUF formats is
//! the command's to say. By default, and for `linear` and a list, a stream
//! is connected at once, as it always was. Asked for every modifier the
//! node lists (`all`), the stream is connected only after the node has
//! answered with its `EnumFormat` parameters: The node is bound when the
//! registry announces it, asked for them, and the core is asked for a
//! round trip (`sync`), whose `done` event comes after the last parameter.
//! A node the registry never announced is connected with the default offer
//! when the registry's first round trip is done, and its record says so.
//!
//! `PipeWire`'s objects belong to the thread that runs their loop, so the
//! whole read happens in [`read`], which blocks: The caller gives it a thread.
//! The loop ends when the window runs out, when every stream has delivered
//! the buffers asked for or has ended, when the connection reports an error,
//! or when the caller says the portal session closed.
//!
//! What the read saw goes to its caller while it runs: At the end of each
//! event that added a member, everything not yet handed over is offered to
//! the caller's [`HandOver`], on the loop's thread. A caller that writes a
//! long run as a stream takes it there, so the read holds the members of one
//! event and no more; one that does not leaves it, and gets it all back when
//! the read ends. Turning members into records is the caller's, so that the
//! arrival of a buffer is stamped before anything is made of it.
//!
//! What a member is as a record is `dissect::capture::pipewire_stream`, and
//! the parameters sent are `dissect::capture::stream_offer`. Both are pure
//! and tested without a stream. Built against libpipewire 1.4.2.

use std::cell::RefCell;
use std::ops::Range;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::Duration;

use pipewire::buffer::Buffer;
use pipewire::context::ContextRc;
use pipewire::main_loop::{MainLoopRc, MainLoopWeak};
use pipewire::node::{Node, NodeListener};
use pipewire::properties::PropertiesBox;
use pipewire::spa::buffer::Data;
use pipewire::spa::buffer::meta::{
    MetaBitmap, MetaCursor, MetaHeader, MetaVideoCrop, MetaVideoDamage, MetaVideoTransform,
};
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::Pod;
use pipewire::spa::sys::{
    spa_chunk, spa_data, spa_meta_bitmap, spa_meta_cursor, spa_meta_header, spa_region,
};
use pipewire::spa::utils::Direction;
use pipewire::stream::{Stream, StreamFlags, StreamListener, StreamRc, StreamState};
use pipewire::types::ObjectType;

use super::Fault;
use crate::dissect::capture::drm_modifier::{Layout, ModifierChoice};
use crate::dissect::capture::marker_read::{self, Geometry, Looked};
use crate::dissect::capture::pipewire_stream::{
    self, BufferSeen, CursorBitmap, CursorImage, CursorMeta, DataBlock, HeaderMeta, ReadBy, Region,
    RowsAt, Seen, StreamMember,
};
use crate::dissect::capture::stream_offer;
use crate::screen_marker::Place;
use crate::timing::monotonic_now_ns;

/// The name the instrument's streams carry in the `PipeWire` graph.
const STREAM_NAME: &str = "dsisee-screen-cast";

/// The id of the core, which stands for the connection in a core error.
const CORE_ID: u32 = 0;

/// `SPA_PARAM_Format`: The parameter a stream's chosen format arrives as.
const PARAM_FORMAT: u32 = 4;

/// `SPA_PARAM_EnumFormat`: The parameter a node lists its formats as.
const PARAM_ENUM_FORMAT: u32 = 3;

/// How long to read, and how many buffers of each stream to record.
#[derive(Debug, Clone)]
pub(crate) struct ReadWindow {
    pub duration: Duration,
    /// Nothing means every buffer that arrives in the duration.
    pub buffer_limit: Option<u64>,
    /// What is looked at of a buffer beyond its description.
    pub looks_at: LooksAt,
    /// Offer memory formats only, and take no DMA-BUF.
    pub memory_buffers: bool,
    /// Which modifiers to offer with the DMA-BUF formats.
    pub modifiers: ModifierChoice,
}

/// What a read looks at of a buffer beyond its description. With none of
/// these nothing a buffer's memory or its cursor's image holds is touched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LooksAt {
    /// Map each buffer and look for a screen marker in its pixels.
    pub markers: bool,
    /// With `markers`: Read a linear DMA-BUF the client library left
    /// unmapped through the helper crate's own mapping.
    pub dmabuf_map: bool,
    /// Hash the image of each cursor bitmap a buffer's metadata carries:
    /// The stream was asked for the cursor as metadata.
    pub cursor_image: bool,
}

/// Why a read is stopped from outside its thread.
enum Stop {
    /// The portal ended the session, with the signal's details.
    PortalSessionClosed(String),
    /// The command is ending: Its time limit ran out, or a signal arrived.
    EndNow,
}

/// The caller's end of the way to stop a read from outside its thread.
pub(crate) struct Stopper(pipewire::channel::Sender<Stop>);

impl Stopper {
    /// Say that the portal ended the session, with the signal's details. The
    /// read records it against every stream still open, and ends.
    pub(crate) fn portal_session_closed(&self, details: String) {
        // A read that has already ended has nobody listening, and nothing is
        // lost by that.
        let _ = self.0.send(Stop::PortalSessionClosed(details));
    }

    /// End the read now, as the window running out would. What was seen until
    /// then is handed back, and nothing is recorded against the streams: They
    /// did not end, the read did.
    pub(crate) fn end_now(&self) {
        let _ = self.0.send(Stop::EndNow);
    }
}

/// The read's end of it.
pub(crate) struct StopSignal(pipewire::channel::Receiver<Stop>);

pub(crate) fn stop_channel() -> (Stopper, StopSignal) {
    let (sender, receiver) = pipewire::channel::channel();
    (Stopper(sender), StopSignal(receiver))
}

/// How far one stream has come.
struct Progress {
    node_id: u32,
    buffers: u64,
    /// It has delivered the buffers asked for, or it has ended.
    done: bool,
    /// The pixel format and size the stream settled on, for reading its
    /// buffers. Nothing until its format has been chosen.
    geometry: Option<Geometry>,
    /// The layout the format's modifier names, which decides whether a
    /// DMA-BUF of the stream is read as rows of pixels.
    layout: Layout,
    /// Where the stream's last buffer had its marker.
    last_marker: Option<Place>,
}

impl Progress {
    fn of(node_id: u32) -> Self {
        Self {
            node_id,
            buffers: 0,
            done: false,
            geometry: None,
            layout: Layout::NotNamed,
            last_marker: None,
        }
    }
}

/// Where a read's members go while it runs. It is called on the loop's
/// thread at the end of each event that added to them, with everything not
/// yet handed over: It takes what it wants, and what it leaves is handed
/// over again with the next, and comes back from [`read`] at the end. A
/// read whose caller writes a stream is so held to the members of one event.
pub(crate) type HandOver = Box<dyn FnMut(&mut Vec<Seen>) + Send>;

/// What the callbacks of one read share. They all run on the loop's thread,
/// one at a time, and none holds this across a call into `PipeWire`.
struct Watch {
    seen: Vec<Seen>,
    hand_over: HandOver,
    /// The `EnumFormat` parameters each node answered with, kept apart from
    /// `seen` for a read that waits for them: What was seen may have been
    /// handed over by the time a stream is connected with them.
    node_formats: Vec<(u32, Vec<u8>)>,
    streams: Vec<Progress>,
    buffer_limit: Option<u64>,
    /// What the read was asked for beyond the buffers' descriptions.
    looks_at: LooksAt,
    memory_buffers: bool,
    modifiers: ModifierChoice,
    /// Nodes whose stream waits for the node's formats, each with the
    /// sequence number of the round trip that ends the wait.
    awaited: Vec<(u32, i32)>,
    /// Nodes whose stream has been connected, or whose connection was tried.
    connected: Vec<u32>,
    /// What went wrong connecting a stream from inside a callback, which
    /// ends the read.
    failed: Option<Fault>,
    main_loop: MainLoopWeak,
}

impl Watch {
    fn note(&mut self, node_id: u32, arrival_ns: u64, member: StreamMember) {
        if let StreamMember::NodeParam { id, param, .. } = &member
            && *id == PARAM_ENUM_FORMAT
            && self.waits_for_formats()
        {
            self.node_formats.push((node_id, param.clone()));
        }
        self.seen.push(Seen {
            node_id,
            arrival_ns,
            member,
        });
    }

    fn quit(&self) {
        if let Some(main_loop) = self.main_loop.upgrade() {
            main_loop.quit();
        }
    }

    /// An event has added what it had to add: Offer it to the caller.
    fn event_ended(&mut self) {
        (self.hand_over)(&mut self.seen);
    }

    /// Whether streams wait for their node's formats before they connect.
    fn waits_for_formats(&self) -> bool {
        self.modifiers == ModifierChoice::All && !self.memory_buffers
    }

    /// The `EnumFormat` parameters a node has answered with so far.
    fn formats_of(&self, node_id: u32) -> Vec<Vec<u8>> {
        self.node_formats
            .iter()
            .filter(|(of_node, _)| *of_node == node_id)
            .map(|(_, param)| param.clone())
            .collect()
    }

    /// The node whose wait the round trip `seq` ends, taken off the list.
    fn awaited_by(&mut self, seq: i32) -> Option<u32> {
        let at = self.awaited.iter().position(|(_, known)| *known == seq)?;
        Some(self.awaited.remove(at).0)
    }

    /// The nodes no stream was connected for and none waits for: The ones
    /// the registry did not announce.
    fn never_announced(&self) -> Vec<u32> {
        self.streams
            .iter()
            .map(|stream| stream.node_id)
            .filter(|node_id| {
                !self.connected.contains(node_id)
                    && !self.awaited.iter().any(|(known, _)| known == node_id)
            })
            .collect()
    }

    /// One stream has nothing more to deliver. The loop ends with the last.
    fn finish(&mut self, node_id: u32) {
        if let Some(stream) = self.streams.iter_mut().find(|s| s.node_id == node_id) {
            stream.done = true;
        }
        if self.streams.iter().all(|stream| stream.done) {
            self.quit();
        }
    }

    /// A buffer, and what was read of its pixels when they were looked at.
    /// The reading is recorded when it ended, after the buffer.
    fn buffer(
        &mut self,
        node_id: u32,
        arrival_ns: u64,
        buffer: BufferSeen,
        read: Option<(Looked, String)>,
    ) {
        let limit = self.buffer_limit;
        let Some(stream) = self.streams.iter_mut().find(|s| s.node_id == node_id) else {
            return;
        };
        if stream.done {
            return;
        }
        stream.buffers += 1;
        let reached = limit.is_some_and(|limit| stream.buffers >= limit);
        self.note(node_id, arrival_ns, StreamMember::Buffer(buffer));
        if let Some((looked, memory)) = read {
            self.note(
                node_id,
                looked.ended_ns,
                StreamMember::MarkerRead { looked, memory },
            );
        }
        if reached {
            self.finish(node_id);
        }
        self.event_ended();
    }

    /// What reading a buffer of a stream needs: The geometry the stream
    /// settled on, and where its last buffer had its marker.
    fn reading_of(&self, node_id: u32) -> (Option<Geometry>, Option<Place>) {
        self.streams
            .iter()
            .find(|stream| stream.node_id == node_id)
            .map_or((None, None), |stream| {
                (stream.geometry.clone(), stream.last_marker)
            })
    }

    /// The layout a stream's format names, which is not named until a
    /// format has been chosen.
    fn layout_of(&self, node_id: u32) -> Layout {
        self.streams
            .iter()
            .find(|stream| stream.node_id == node_id)
            .map_or(Layout::NotNamed, |stream| stream.layout.clone())
    }

    fn marker_seen_at(&mut self, node_id: u32, place: Option<Place>) {
        if let Some(stream) = self.streams.iter_mut().find(|s| s.node_id == node_id) {
            stream.last_marker = place;
        }
    }

    /// A stream's chosen format, kept for reading its buffers.
    fn format_chosen(&mut self, node_id: u32, param: &[u8]) {
        if let Some(stream) = self.streams.iter_mut().find(|s| s.node_id == node_id) {
            stream.geometry = pipewire_stream::settled_geometry(param);
            stream.layout = pipewire_stream::settled_layout(param);
            stream.last_marker = None;
        }
    }

    fn state_changed(
        &mut self,
        node_id: u32,
        arrival_ns: u64,
        old: &StreamState,
        new: &StreamState,
    ) {
        let (new_name, error) = state_words(new);
        self.note(
            node_id,
            arrival_ns,
            StreamMember::StateChanged {
                old: state_words(old).0.to_owned(),
                new: new_name.to_owned(),
                error: error.clone(),
            },
        );
        if let Some(how) = ending_of(new) {
            self.note(
                node_id,
                arrival_ns,
                StreamMember::Closed { how, detail: error },
            );
            self.finish(node_id);
        }
        self.event_ended();
    }

    fn core_error(&mut self, arrival_ns: u64, id: u32, seq: i32, res: i32, message: &str) {
        self.note(
            CORE_ID,
            arrival_ns,
            StreamMember::CoreError {
                id,
                seq,
                res,
                message: message.to_owned(),
            },
        );
        // An error on the core is an error of the connection, and nothing
        // more arrives on it. An error on another proxy reaches its stream as
        // a change of state.
        if id == CORE_ID {
            self.quit();
        }
        self.event_ended();
    }

    fn portal_session_closed(&mut self, arrival_ns: u64, details: &str) {
        let open: Vec<u32> = self
            .streams
            .iter()
            .filter(|stream| !stream.done)
            .map(|stream| stream.node_id)
            .collect();
        for node_id in open {
            self.note(
                node_id,
                arrival_ns,
                StreamMember::Closed {
                    how: "portal_session_closed",
                    detail: Some(details.to_owned()),
                },
            );
        }
        self.quit();
        self.event_ended();
    }
}

/// A stream state in `PipeWire`'s own word for it (`pw_stream_state_as_string`),
/// and the error text an error state came with.
pub(super) fn state_words(state: &StreamState) -> (&'static str, Option<String>) {
    match state {
        StreamState::Error(message) => ("error", (!message.is_empty()).then(|| message.clone())),
        StreamState::Unconnected => ("unconnected", None),
        StreamState::Connecting => ("connecting", None),
        StreamState::Paused => ("paused", None),
        StreamState::Streaming => ("streaming", None),
    }
}

/// How a stream ended, when the state it entered is an end. A stream starts
/// unconnected and is told only of changes, so entering that state is always
/// a return to it.
pub(super) fn ending_of(new: &StreamState) -> Option<&'static str> {
    match new {
        StreamState::Error(_) => Some("stream_error"),
        StreamState::Unconnected => Some("stream_unconnected"),
        _ => None,
    }
}

fn region_of(raw: &spa_region) -> Region {
    Region {
        x: raw.position.x,
        y: raw.position.y,
        width: raw.size.width,
        height: raw.size.height,
    }
}

pub(super) fn header_of(raw: &spa_meta_header) -> HeaderMeta {
    HeaderMeta {
        flags: raw.flags,
        offset: raw.offset,
        pts: raw.pts,
        dts_offset: raw.dts_offset,
        seq: raw.seq,
    }
}

fn cursor_of(raw: &spa_meta_cursor, bitmap: Option<&spa_meta_bitmap>) -> CursorMeta {
    CursorMeta {
        id: raw.id,
        flags: raw.flags,
        position: (raw.position.x, raw.position.y),
        hotspot: (raw.hotspot.x, raw.hotspot.y),
        bitmap_offset: raw.bitmap_offset,
        bitmap: bitmap.map(|bitmap| CursorBitmap {
            format: bitmap.format,
            width: bitmap.size.width,
            height: bitmap.size.height,
            stride: bitmap.stride,
            offset: bitmap.offset,
            image: None,
        }),
    }
}

/// The length and the hash of a cursor's image, in the place of it. The
/// bytes are fed to the digest where the client library hands them out and
/// are not copied or kept. `bytes` is nothing where the library gave none.
fn image_of(extent: Result<u64, String>, bytes: Option<&[u8]>) -> CursorImage {
    let length = match extent {
        Ok(length) => length,
        Err(why) => return CursorImage::NotHashed(why),
    };
    let Some(bytes) = bytes.filter(|bytes| bytes.len() as u64 == length) else {
        return CursorImage::NotHashed(
            "the PipeWire client library handed out no image of the size the bitmap names"
                .to_owned(),
        );
    };
    let started_ns = monotonic_now_ns();
    let mut digest = crate::fingerprint::Sha256::default();
    digest.update(bytes);
    let sha256 = digest.finish();
    CursorImage::Hashed {
        length,
        sha256,
        took_ns: monotonic_now_ns().saturating_sub(started_ns),
    }
}

/// A buffer's cursor metadata, and what stands for its image: The length
/// and the hash with `hash`, and why it was not looked at without.
fn cursor_seen(meta: &MetaCursor, hash: bool) -> CursorMeta {
    let mut seen = cursor_of(meta.as_raw(), meta.bitmap().map(MetaBitmap::as_raw));
    let bitmap_offset = seen.bitmap_offset;
    if let (Some(described), Some(bitmap)) = (seen.bitmap.as_mut(), meta.bitmap()) {
        described.image = Some(if hash {
            // The producer's numbers are held to the most the instrument
            // asked for before the library is asked for the slice they name.
            let extent = pipewire_stream::image_extent(bitmap_offset, described);
            let bytes = extent.as_ref().ok().and_then(|_| bitmap.bitmap_data());
            image_of(extent, bytes)
        } else {
            CursorImage::NotHashed(pipewire_stream::IMAGE_NOT_ASKED.to_owned())
        });
    }
    seen
}

pub(super) fn data_block_of(raw: &spa_data, chunk: &spa_chunk) -> DataBlock {
    DataBlock {
        kind: raw.type_,
        flags: raw.flags,
        fd: raw.fd,
        map_offset: raw.mapoffset,
        max_size: raw.maxsize,
        chunk_offset: chunk.offset,
        chunk_size: chunk.size,
        chunk_stride: chunk.stride,
        chunk_flags: chunk.flags,
    }
}

/// The description of one dequeued buffer: Its data blocks and each metadata
/// block it carries. The memory a data block names is not touched. With
/// `hash_cursor`, the image of a cursor bitmap in the metadata is hashed.
fn buffer_seen(buffer: &mut Buffer<'_>, hash_cursor: bool) -> BufferSeen {
    let header = buffer
        .find_meta::<MetaHeader>()
        .map(|meta| header_of(meta.as_raw()));
    let video_crop = buffer
        .find_meta::<MetaVideoCrop>()
        .map(|meta| region_of(&meta.meta_region().as_raw().region));
    let video_damage = buffer.find_meta::<MetaVideoDamage>().map(|meta| {
        meta.iter()
            .map(|damaged| region_of(&damaged.as_raw().region))
            .collect()
    });
    let cursor = buffer
        .find_meta::<MetaCursor>()
        .map(|meta| cursor_seen(meta, hash_cursor));
    let video_transform = buffer
        .find_meta::<MetaVideoTransform>()
        .map(|meta| meta.transform().as_raw());
    let datas = buffer
        .datas_mut()
        .iter()
        .filter_map(|data| {
            // libpipewire lays every buffer out with a chunk per data block.
            // One without would have no size, stride or offset to record.
            if data.as_raw().chunk.is_null() {
                tracing::warn!("a data block has no chunk and is left out of its buffer's record");
                return None;
            }
            Some(data_block_of(data.as_raw(), data.chunk().as_raw()))
        })
        .collect();
    BufferSeen {
        datas,
        header,
        video_crop,
        video_damage,
        cursor,
        video_transform,
    }
}

/// Parameters as libspa takes them. Each is read in place, so its bytes have
/// to start where a POD may: On a multiple of eight.
pub(super) fn as_pods(params: &[Vec<u8>]) -> Result<Vec<&Pod>, Fault> {
    params
        .iter()
        .map(|bytes| {
            if bytes.as_ptr().align_offset(align_of::<u64>()) != 0 {
                return Err(Fault::failed(
                    "a stream parameter's bytes are not aligned for a POD",
                ));
            }
            Pod::from_bytes(bytes)
                .ok_or_else(|| Fault::failed("a stream parameter's bytes are not one whole POD"))
        })
        .collect()
}

pub(super) fn failed(doing: &'static str) -> impl Fn(pipewire::Error) -> Fault {
    move |error| Fault::failed(format!("{doing}: {error}"))
}

/// The rows of a DMA-BUF, copied out by the helper crate. `holder` is the
/// borrow of the data block `reported` was read from, and `at` where the
/// rows are, which may be a refusal and is then the answer for any rows.
fn copy_through_helper<Holder: ?Sized>(
    holder: &Holder,
    reported: lamco_dmabuf_read::Reported,
    at: &Result<RowsAt, String>,
    wanted: Range<u32>,
) -> Result<Vec<u8>, String> {
    let refused =
        |refusal: lamco_dmabuf_read::Refused| pipewire_stream::helper_refused(&refusal.to_string());
    let at = at.as_ref().map_err(Clone::clone)?;
    let plane = lamco_dmabuf_read::Plane {
        offset: at.offset,
        size: at.size,
        stride: at.stride,
        height: at.height,
    };
    lamco_dmabuf_read::with_descriptor_of(holder, reported, |lent| lent.copy_rows(&plane, wanted))
        .map_err(refused)?
        .map_err(refused)
}

/// Look for a screen marker in a linear DMA-BUF the client library left
/// unmapped, through rows the helper crate copies out of it.
fn look_through_helper(
    data: &Data,
    block: Option<&DataBlock>,
    geometry: Option<&Geometry>,
    last: &mut Option<Place>,
) -> Looked {
    let at = block
        .ok_or_else(|| "the data block has no chunk, so no stride to read rows by".to_owned())
        .and_then(|block| {
            pipewire_stream::rows_at(block, geometry.map_or(0, |settled| settled.height))
        });
    // The number and the size are read from the very block the borrow is
    // of, which is what the helper's contract asks, and each lending ends
    // with the copy it is for, inside the `process` event the buffer was
    // dequeued in.
    let reported = lamco_dmabuf_read::Reported {
        raw: data.as_raw().fd,
        max_size: u64::from(data.as_raw().maxsize),
    };
    marker_read::look_through_rows(
        &mut |wanted| copy_through_helper(data, reported, &at, wanted),
        geometry,
        last,
    )
}

/// Look for a screen marker in a dequeued buffer's first data block: Where
/// the client library mapped it, or, for a linear DMA-BUF it did not map and
/// with `dmabuf_map`, through the helper crate. What comes back is the
/// reading and the memory it was made in, in words. `format` is what the
/// stream settled on, with the layout its modifier names; the stride is the
/// chunk's. A DMA-BUF in a layout that is not the linear one is not
/// searched, mapped or not.
fn look_for_marker(
    buffer: &mut Buffer<'_>,
    (format, layout): (Option<&Geometry>, &Layout),
    dmabuf_map: bool,
    last: &mut Option<Place>,
) -> (Looked, String) {
    let Some(data) = buffer.datas_mut().first_mut() else {
        let none = marker_read::look_in(None, "the buffer has no data block", 0, format, last);
        return (none, "no data block".to_owned());
    };
    let (kind, flags) = (data.as_raw().type_, data.as_raw().flags);
    // libpipewire lays every buffer out with a chunk per data block. One
    // without has no offset and no stride to read by.
    let block = (!data.as_raw().chunk.is_null())
        .then(|| data_block_of(data.as_raw(), data.chunk().as_raw()));
    let (offset, stride) = block
        .as_ref()
        .map_or((0, 0), |block| (block.chunk_offset, block.chunk_stride));
    let geometry = format.map(|settled| Geometry {
        stride: u32::try_from(stride).unwrap_or(0),
        ..settled.clone()
    });
    let is_mapped = data.data().is_some();
    let not_read = match pipewire_stream::read_by((kind, flags), is_mapped, layout, dmabuf_map) {
        ReadBy::Helper => {
            let looked = look_through_helper(data, block.as_ref(), geometry.as_ref(), last);
            return (
                looked,
                pipewire_stream::memory_through_helper(flags, layout),
            );
        }
        ReadBy::Library => None,
        ReadBy::Nothing(why) => Some(why),
    };
    let memory = pipewire_stream::memory_of(kind, flags, is_mapped, layout);
    let mapped = data.data().map(|bytes| &*bytes);
    let looked = marker_read::look_in(
        // Memory that is not to be read is not handed on, mapped or not.
        mapped.filter(|_| not_read.is_none()),
        not_read.as_deref().unwrap_or_default(),
        offset as usize,
        geometry.as_ref(),
        last,
    );
    (looked, memory)
}

/// Answer a chosen format with the buffers and metadata the instrument takes,
/// and say what was sent.
fn answer_format(stream: &Stream, memory_buffers: bool) -> StreamMember {
    let params = if memory_buffers {
        stream_offer::memory_requirements()
    } else {
        stream_offer::buffer_requirements()
    };
    let error = match as_pods(&params) {
        Ok(mut pods) => stream
            .update_params(&mut pods)
            .err()
            .map(|error| error.to_string()),
        Err(fault) => Some(fault.to_string()),
    };
    StreamMember::UpdateParams { params, error }
}

type Shared = Rc<RefCell<Watch>>;

/// The streams of a read with their listeners, kept until the read ends.
type Streams = Rc<RefCell<Vec<(StreamListener<u32>, StreamRc)>>>;

/// The nodes a read bound to ask for their formats, with their listeners.
type Nodes = Rc<RefCell<Vec<(NodeListener, Node)>>>;

/// What connects the streams of a read, shared by the callbacks that do it.
#[derive(Clone)]
struct Connecting {
    core: pipewire::core::CoreRc,
    watch: Shared,
    streams: Streams,
    /// The round trip after which every node the registry holds has been
    /// announced. Set only when streams wait for their node's formats.
    announced: Rc<std::cell::Cell<Option<i32>>>,
}

impl Connecting {
    /// Connect the stream of a node from inside a callback, where a fault
    /// has nowhere to return to: It is kept, and ends the read.
    fn later(&self, node_id: u32, node_formats: Option<&[Vec<u8>]>) {
        if self.watch.borrow().connected.contains(&node_id) {
            return;
        }
        match connect_stream(&self.core, node_id, node_formats, &self.watch) {
            Ok(stream) => self.streams.borrow_mut().push(stream),
            Err(fault) => {
                let mut watch = self.watch.borrow_mut();
                watch.failed.get_or_insert(fault);
                watch.quit();
            }
        }
    }

    /// A round trip of the core is done. One that a node's formats were
    /// waited for with connects that node's stream with them; the one after
    /// the registry's first announcements connects every stream whose node
    /// was not among them, which has no formats to wait for.
    fn round_trip_done(&self, seq: i32) {
        let answered = self.watch.borrow_mut().awaited_by(seq);
        if let Some(node_id) = answered {
            let formats = self.watch.borrow().formats_of(node_id);
            self.later(node_id, Some(&formats));
        }
        if self.announced.get() == Some(seq) {
            let missing = self.watch.borrow().never_announced();
            for node_id in missing {
                self.later(node_id, None);
            }
        }
    }

    /// The core's listener: An error of the connection or of a proxy, and
    /// the end of each round trip.
    fn listen_to_core(&self) -> pipewire::core::Listener {
        self.core
            .add_listener_local()
            .error({
                let watch = Rc::clone(&self.watch);
                move |id, seq, res, message| {
                    let arrival_ns = monotonic_now_ns();
                    watch
                        .borrow_mut()
                        .core_error(arrival_ns, id, seq, res, message);
                }
            })
            .done({
                let connecting = self.clone();
                move |id, seq| {
                    if id == CORE_ID {
                        connecting.round_trip_done(seq.seq());
                    }
                }
            })
            .register()
    }

    /// The registry's listener: Each wanted node is bound and asked for its
    /// formats when it is announced. Where streams wait for those, a round
    /// trip is asked for behind the question, and its end is the answer's.
    fn listen_to_registry(
        &self,
        registry: &pipewire::registry::RegistryRc,
        nodes: &Nodes,
        wanted: Vec<u32>,
    ) -> pipewire::registry::Listener {
        registry
            .add_listener_local()
            .global({
                let registry = registry.downgrade();
                let nodes = Rc::clone(nodes);
                let connecting = self.clone();
                move |global| {
                    if global.type_ != ObjectType::Node || !wanted.contains(&global.id) {
                        return;
                    }
                    let Some(registry) = registry.upgrade() else {
                        return;
                    };
                    let bound = enumerate_formats(&registry, global, &connecting.watch);
                    if connecting.watch.borrow().waits_for_formats() {
                        // A node that could not be bound or asked has no
                        // answer to wait for.
                        match bound.as_ref().and_then(|_| connecting.core.sync(0).ok()) {
                            Some(seq) => connecting
                                .watch
                                .borrow_mut()
                                .awaited
                                .push((global.id, seq.seq())),
                            None => connecting.later(global.id, None),
                        }
                    }
                    nodes.borrow_mut().extend(bound);
                }
            })
            .register()
    }

    /// Connect every stream at once, or, where streams wait for their
    /// node's formats, ask for the round trip that says the registry has
    /// announced what it holds.
    fn begin(&self, node_ids: &[u32]) -> Result<(), Fault> {
        if self.watch.borrow().waits_for_formats() {
            let seq = self
                .core
                .sync(0)
                .map_err(failed("asking the PipeWire remote for a round trip"))?;
            self.announced.set(Some(seq.seq()));
            return Ok(());
        }
        for node_id in node_ids {
            let stream = connect_stream(&self.core, *node_id, None, &self.watch)?;
            self.streams.borrow_mut().push(stream);
        }
        Ok(())
    }
}

/// The stream's `process` event: Every buffer that is ready is dequeued,
/// stamped, described, read when that was asked for, and given back, and
/// what was seen of it is noted, one buffer at a time.
fn dequeue_buffers(stream: &Stream, node_id: u32, watch: &Shared) {
    while let Some(mut buffer) = stream.dequeue_buffer() {
        let arrival_ns = monotonic_now_ns();
        // The pixels are looked at only when that was asked for, and after
        // the arrival was stamped.
        let looks_at = watch.borrow().looks_at;
        let seen = buffer_seen(&mut buffer, looks_at.cursor_image);
        let read = looks_at.markers.then(|| {
            let (geometry, mut last) = watch.borrow().reading_of(node_id);
            let layout = watch.borrow().layout_of(node_id);
            let read = look_for_marker(
                &mut buffer,
                (geometry.as_ref(), &layout),
                looks_at.dmabuf_map,
                &mut last,
            );
            watch.borrow_mut().marker_seen_at(node_id, last);
            read
        });
        // Back to the producer before anything else is done.
        drop(buffer);
        watch.borrow_mut().buffer(node_id, arrival_ns, seen, read);
    }
}

/// One stream on `node_id`, with its listener registered and its connection
/// asked for. The listener is first in the pair so that it is dropped first.
/// `node_formats` is the node's own `EnumFormat` parameters when they were
/// read first, which an offer of every modifier the node lists is made from.
fn connect_stream(
    core: &pipewire::core::CoreRc,
    node_id: u32,
    node_formats: Option<&[Vec<u8>]>,
    watch: &Shared,
) -> Result<(StreamListener<u32>, StreamRc), Fault> {
    watch.borrow_mut().connected.push(node_id);
    let mut properties = PropertiesBox::new();
    properties.insert(*pipewire::keys::MEDIA_TYPE, "Video");
    properties.insert(*pipewire::keys::MEDIA_CATEGORY, "Capture");
    properties.insert(*pipewire::keys::MEDIA_ROLE, "Screen");
    let stream = StreamRc::new(core.clone(), STREAM_NAME, properties)
        .map_err(failed("creating the PipeWire stream"))?;

    let listener = stream
        .add_local_listener_with_user_data(node_id)
        .state_changed({
            let watch = Rc::clone(watch);
            move |_stream, node_id, old, new| {
                let arrival_ns = monotonic_now_ns();
                watch
                    .borrow_mut()
                    .state_changed(*node_id, arrival_ns, &old, &new);
            }
        })
        .param_changed({
            let watch = Rc::clone(watch);
            move |stream, node_id, id, param| {
                let arrival_ns = monotonic_now_ns();
                let chosen = param.is_some() && id == PARAM_FORMAT;
                let bytes = param.map(|pod| pod.as_bytes().to_vec());
                let memory_buffers = {
                    let mut watch = watch.borrow_mut();
                    if let (true, Some(bytes)) = (chosen, &bytes) {
                        watch.format_chosen(*node_id, bytes);
                    }
                    watch.note(
                        *node_id,
                        arrival_ns,
                        StreamMember::ParamChanged { id, param: bytes },
                    );
                    watch.memory_buffers
                };
                if chosen {
                    let requested_ns = monotonic_now_ns();
                    let answer = answer_format(stream, memory_buffers);
                    watch.borrow_mut().note(*node_id, requested_ns, answer);
                }
                watch.borrow_mut().event_ended();
            }
        })
        .process({
            let watch = Rc::clone(watch);
            move |stream, node_id| dequeue_buffers(stream, *node_id, &watch)
        })
        .register()
        .map_err(failed("listening to the PipeWire stream"))?;

    let (read_markers, offer) = {
        let watch = watch.borrow();
        (
            watch.looks_at.markers,
            stream_offer::offer(&watch.modifiers, watch.memory_buffers, node_formats),
        )
    };
    let mut pods = as_pods(&offer.formats)?;
    {
        let mut watch = watch.borrow_mut();
        watch.note(
            node_id,
            monotonic_now_ns(),
            StreamMember::Connect {
                accepted: offer.formats.clone(),
                modifiers: offer.modifiers.clone(),
            },
        );
        watch.event_ended();
    }
    // Mapping is asked of the library only when the pixels are to be read.
    let flags = if read_markers {
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS
    } else {
        StreamFlags::AUTOCONNECT
    };
    stream
        .connect(Direction::Input, Some(node_id), flags, &mut pods)
        .map_err(failed("connecting the PipeWire stream"))?;
    Ok((listener, stream))
}

/// Bind a stream's node and ask it for the formats it enumerates. Each
/// answer is a `param` event of the node.
fn enumerate_formats(
    registry: &pipewire::registry::Registry,
    global: &pipewire::registry::GlobalObject<&pipewire::spa::utils::dict::DictRef>,
    watch: &Shared,
) -> Option<(NodeListener, Node)> {
    let node_id = global.id;
    let node: Node = match registry.bind(global) {
        Ok(node) => node,
        Err(error) => {
            tracing::warn!("binding node {node_id} to read its formats: {error}");
            return None;
        }
    };
    let listener = node
        .add_listener_local()
        .param({
            let watch = Rc::clone(watch);
            move |_seq, id, index, _next, param| {
                let arrival_ns = monotonic_now_ns();
                let Some(param) = param else {
                    return;
                };
                let mut watch = watch.borrow_mut();
                watch.note(
                    node_id,
                    arrival_ns,
                    StreamMember::NodeParam {
                        id: id.as_raw(),
                        index,
                        param: param.as_bytes().to_vec(),
                    },
                );
                watch.event_ended();
            }
        })
        .register();
    node.enum_params(0, Some(ParamType::EnumFormat), 0, u32::MAX);
    Some((listener, node))
}

/// Read the streams of `node_ids` on the connection `remote`, for as long as
/// `window` says. Everything seen is offered to `hand_over` at the end of
/// the event it was seen in, in the order it was seen, and what `hand_over`
/// did not take is handed back when the read ends.
///
/// This blocks its thread for the length of the read.
pub(crate) fn read(
    remote: OwnedFd,
    node_ids: &[u32],
    window: &ReadWindow,
    stop: StopSignal,
    hand_over: HandOver,
) -> Result<Vec<Seen>, Fault> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None).map_err(failed("creating the PipeWire loop"))?;
    let context =
        ContextRc::new(&main_loop, None).map_err(failed("creating the PipeWire context"))?;
    let core = context.connect_fd_rc(remote, None).map_err(failed(
        "connecting to the PipeWire remote the portal handed out",
    ))?;

    let watch: Shared = Rc::new(RefCell::new(Watch {
        seen: Vec::new(),
        hand_over,
        node_formats: Vec::new(),
        streams: node_ids.iter().copied().map(Progress::of).collect(),
        buffer_limit: window.buffer_limit,
        looks_at: window.looks_at,
        memory_buffers: window.memory_buffers,
        modifiers: window.modifiers.clone(),
        awaited: Vec::new(),
        connected: Vec::new(),
        failed: None,
        main_loop: main_loop.downgrade(),
    }));
    let connecting = Connecting {
        core: core.clone(),
        watch: Rc::clone(&watch),
        streams: Rc::default(),
        announced: Rc::default(),
    };
    let _core_listener = connecting.listen_to_core();
    let registry = core
        .get_registry_rc()
        .map_err(failed("getting the PipeWire registry"))?;
    let nodes: Nodes = Rc::default();
    let _registry_listener = connecting.listen_to_registry(&registry, &nodes, node_ids.to_vec());
    connecting.begin(node_ids)?;

    let timer = main_loop.loop_().add_timer({
        let main_loop = main_loop.downgrade();
        move |_expirations| {
            if let Some(main_loop) = main_loop.upgrade() {
                main_loop.quit();
            }
        }
    });
    // A timer set to zero is a timer switched off, and the loop would not end.
    timer
        .update_timer(Some(window.duration.max(Duration::from_millis(1))), None)
        .into_result()
        .map_err(|error| Fault::failed(format!("setting the read's time limit: {error}")))?;

    let _stop = stop.0.attach(main_loop.loop_(), {
        let watch = Rc::clone(&watch);
        let main_loop = main_loop.downgrade();
        move |why: Stop| match why {
            Stop::PortalSessionClosed(details) => {
                let arrival_ns = monotonic_now_ns();
                watch
                    .borrow_mut()
                    .portal_session_closed(arrival_ns, &details);
            }
            Stop::EndNow => {
                if let Some(main_loop) = main_loop.upgrade() {
                    main_loop.quit();
                }
            }
        }
    });

    main_loop.run();

    // The listeners go before the streams and the nodes they listen to, and
    // those before the registry and the core.
    connecting.streams.borrow_mut().clear();
    nodes.borrow_mut().clear();
    if let Some(fault) = watch.borrow_mut().failed.take() {
        return Err(fault);
    }
    Ok(std::mem::take(&mut watch.borrow_mut().seen))
}

#[cfg(test)]
mod tests {
    use pipewire::spa::pod::deserialize::PodDeserializer;
    use pipewire::spa::pod::{ChoiceValue, Value};
    use pipewire::spa::sys::{spa_point, spa_rectangle};
    use pipewire::spa::utils::{Choice, ChoiceEnum, ChoiceFlags};

    use super::*;

    fn watch_of(node_ids: &[u32], buffer_limit: Option<u64>) -> Watch {
        Watch {
            seen: Vec::new(),
            // A caller that takes nothing: Everything stays in `seen`.
            hand_over: Box::new(|_| {}),
            node_formats: Vec::new(),
            streams: node_ids.iter().copied().map(Progress::of).collect(),
            buffer_limit,
            looks_at: LooksAt::default(),
            memory_buffers: false,
            modifiers: ModifierChoice::Auto,
            awaited: Vec::new(),
            connected: Vec::new(),
            failed: None,
            // A loop that is gone by the time anything asks it to quit, so
            // that quitting is nothing.
            main_loop: {
                pipewire::init();
                MainLoopRc::new(None).unwrap().downgrade()
            },
        }
    }

    #[test]
    fn a_stream_waits_for_its_nodes_formats_only_when_every_modifier_was_asked_for() {
        let mut watch = watch_of(&[87, 91], None);
        assert!(!watch.waits_for_formats());
        watch.modifiers = ModifierChoice::Linear;
        assert!(!watch.waits_for_formats());
        watch.modifiers = ModifierChoice::All;
        assert!(watch.waits_for_formats());
        // A consumer of memory only has no modifier to wait for.
        watch.memory_buffers = true;
        assert!(!watch.waits_for_formats());
        watch.memory_buffers = false;

        // Node 87 was announced and asked, and its answer is round trip 5.
        watch.awaited.push((87, 5));
        let format = stream_offer::video_format(8, &[0x0100_0000_0000_0009]);
        watch.note(
            87,
            1,
            StreamMember::NodeParam {
                id: PARAM_ENUM_FORMAT,
                index: 0,
                param: format.clone(),
            },
        );
        // Another parameter of the node, and a format of another node, are
        // not this node's formats.
        watch.note(
            87,
            2,
            StreamMember::NodeParam {
                id: PARAM_FORMAT,
                index: 0,
                param: vec![0; 8],
            },
        );
        watch.note(
            91,
            3,
            StreamMember::NodeParam {
                id: PARAM_ENUM_FORMAT,
                index: 0,
                param: vec![0; 8],
            },
        );
        assert_eq!(watch.formats_of(87), [format]);
        // Node 91 was never announced: Nothing waits for it and nothing was
        // connected for it.
        assert_eq!(watch.never_announced(), [91]);
        assert_eq!(watch.awaited_by(4), None);
        assert_eq!(watch.awaited_by(5), Some(87));
        assert_eq!(watch.awaited_by(5), None);
        watch.connected.push(87);
        watch.connected.push(91);
        assert_eq!(watch.never_announced(), Vec::<u32>::new());
    }

    #[test]
    fn each_event_offers_what_it_added_and_a_caller_that_takes_it_leaves_the_read_nothing() {
        use std::sync::{Arc, Mutex};

        let taken: Arc<Mutex<Vec<Vec<Seen>>>> = Arc::default();
        let mut watch = watch_of(&[87], None);
        watch.modifiers = ModifierChoice::All;
        watch.hand_over = Box::new({
            let taken = Arc::clone(&taken);
            move |seen| taken.lock().unwrap().push(std::mem::take(seen))
        });

        // A node's format, as the node's `param` event notes it and then
        // ends: Handed over, and still there to connect the stream with.
        let format = stream_offer::video_format(8, &[0]);
        watch.note(
            87,
            1,
            StreamMember::NodeParam {
                id: PARAM_ENUM_FORMAT,
                index: 0,
                param: format.clone(),
            },
        );
        watch.event_ended();
        assert_eq!(watch.seen, Vec::new());
        assert_eq!(watch.formats_of(87), [format]);

        watch.state_changed(87, 2, &StreamState::Unconnected, &StreamState::Connecting);
        // A buffer and what was read of it are one event's.
        let looked = marker_read::look_in(None, "x", 0, None, &mut None);
        watch.buffer(87, 3, BufferSeen::default(), Some((looked, String::new())));
        watch.buffer(87, 4, BufferSeen::default(), None);
        watch.core_error(5, 3, 1, -22, "no permission");
        watch.portal_session_closed(6, "{}");
        assert_eq!(watch.seen, Vec::new());

        let sizes: Vec<usize> = taken.lock().unwrap().iter().map(Vec::len).collect();
        assert_eq!(sizes, [1, 1, 2, 1, 1, 1]);
        // In the order they were seen, the reading right behind its buffer.
        let kinds: Vec<&str> = taken
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .map(|seen| match seen.member {
                StreamMember::NodeParam { .. } => "node_param",
                StreamMember::StateChanged { .. } => "state",
                StreamMember::Buffer(_) => "buffer",
                StreamMember::MarkerRead { .. } => "read",
                StreamMember::CoreError { .. } => "core_error",
                StreamMember::Closed { .. } => "closed",
                _ => "other",
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "node_param",
                "state",
                "buffer",
                "read",
                "buffer",
                "core_error",
                "closed"
            ]
        );

        // A caller that takes nothing leaves everything with the read, which
        // is what a capture that is not a long run does.
        let mut kept = watch_of(&[87], None);
        kept.buffer(87, 1, BufferSeen::default(), None);
        kept.buffer(87, 2, BufferSeen::default(), None);
        assert_eq!(kept.seen.len(), 2);
    }

    fn size_of<T>() -> i32 {
        i32::try_from(std::mem::size_of::<T>()).unwrap()
    }

    #[test]
    fn a_state_is_recorded_in_pipewires_own_word_with_its_error() {
        assert_eq!(
            state_words(&StreamState::Unconnected),
            ("unconnected", None)
        );
        assert_eq!(state_words(&StreamState::Connecting), ("connecting", None));
        assert_eq!(state_words(&StreamState::Paused), ("paused", None));
        assert_eq!(state_words(&StreamState::Streaming), ("streaming", None));
        assert_eq!(
            state_words(&StreamState::Error("no more input formats".to_owned())),
            ("error", Some("no more input formats".to_owned()))
        );
        // An error state with no text has no error to record.
        assert_eq!(
            state_words(&StreamState::Error(String::new())),
            ("error", None)
        );
    }

    #[test]
    fn an_error_and_a_return_to_unconnected_end_a_stream_and_nothing_else_does() {
        assert_eq!(
            ending_of(&StreamState::Error("x".to_owned())),
            Some("stream_error")
        );
        assert_eq!(
            ending_of(&StreamState::Unconnected),
            Some("stream_unconnected")
        );
        assert_eq!(ending_of(&StreamState::Connecting), None);
        assert_eq!(ending_of(&StreamState::Paused), None);
        assert_eq!(ending_of(&StreamState::Streaming), None);
    }

    #[test]
    fn a_state_change_is_one_member_and_an_ending_adds_how_the_stream_closed() {
        let mut watch = watch_of(&[87], None);
        watch.state_changed(87, 10, &StreamState::Unconnected, &StreamState::Connecting);
        watch.state_changed(87, 20, &StreamState::Connecting, &StreamState::Paused);
        watch.state_changed(
            87,
            30,
            &StreamState::Paused,
            &StreamState::Error("no more input formats".to_owned()),
        );
        assert_eq!(watch.seen.len(), 4);
        assert_eq!(
            watch.seen[1].member,
            StreamMember::StateChanged {
                old: "connecting".to_owned(),
                new: "paused".to_owned(),
                error: None,
            }
        );
        assert_eq!(
            watch.seen[2].member,
            StreamMember::StateChanged {
                old: "paused".to_owned(),
                new: "error".to_owned(),
                error: Some("no more input formats".to_owned()),
            }
        );
        assert_eq!(
            watch.seen[3],
            Seen {
                node_id: 87,
                arrival_ns: 30,
                member: StreamMember::Closed {
                    how: "stream_error",
                    detail: Some("no more input formats".to_owned()),
                },
            }
        );
        assert!(watch.streams[0].done);
    }

    #[test]
    fn buffers_are_recorded_up_to_the_limit_of_each_stream() {
        let mut watch = watch_of(&[87, 91], Some(2));
        for arrival_ns in 1..=4 {
            watch.buffer(87, arrival_ns, BufferSeen::default(), None);
        }
        watch.buffer(91, 5, BufferSeen::default(), None);
        // A node nobody asked for is not a stream of this read.
        watch.buffer(12, 6, BufferSeen::default(), None);

        let of_node = |node_id| {
            watch
                .seen
                .iter()
                .filter(|seen| seen.node_id == node_id)
                .count()
        };
        assert_eq!(of_node(87), 2);
        assert_eq!(of_node(91), 1);
        assert_eq!(of_node(12), 0);
        assert!(watch.streams[0].done);
        assert!(!watch.streams[1].done);

        let unlimited = &mut watch_of(&[87], None);
        for arrival_ns in 1..=40 {
            unlimited.buffer(87, arrival_ns, BufferSeen::default(), None);
        }
        assert_eq!(unlimited.seen.len(), 40);
        assert!(!unlimited.streams[0].done);
    }

    #[test]
    fn what_was_read_of_a_buffer_follows_it_and_the_chosen_format_is_kept_for_reading() {
        use crate::dissect::capture::spa_pod::bytes::negotiated_video_format;

        let mut watch = watch_of(&[87], Some(1));
        assert_eq!(watch.reading_of(87), (None, None));
        let chosen =
            negotiated_video_format(8, None, (640, 360), (0, 1), [(60, 1), (1, 1), (1000, 1)]);
        watch.format_chosen(87, &chosen);
        let (geometry, last) = watch.reading_of(87);
        let geometry = geometry.unwrap();
        assert_eq!(
            (geometry.width, geometry.height, geometry.format.as_str()),
            (640, 360, "BGRx")
        );
        assert_eq!(last, None);
        // A node nobody asked for has nothing to read by.
        assert_eq!(watch.reading_of(12), (None, None));

        // A buffer the library did not map: Not read, and recorded after the
        // buffer it is about.
        let looked = marker_read::look_in(
            None,
            marker_read::DMA_BUF_NOT_MAPPABLE,
            0,
            Some(&geometry),
            &mut None,
        );
        let memory = pipewire_stream::memory_of(3, 1, false, &watch.layout_of(87));
        assert_eq!(watch.layout_of(87), Layout::NotNamed);
        // A stream that settles on a tiled layout is known as that.
        let tiled = negotiated_video_format(
            8,
            Some(0x0100_0000_0000_0009),
            (640, 360),
            (0, 1),
            [(60, 1), (1, 1), (1000, 1)],
        );
        watch.format_chosen(87, &tiled);
        assert_eq!(watch.layout_of(87), Layout::Other(0x0100_0000_0000_0009));
        assert_eq!(watch.layout_of(12), Layout::NotNamed);
        watch.buffer(
            87,
            5,
            BufferSeen::default(),
            Some((looked.clone(), memory.clone())),
        );
        assert_eq!(watch.seen.len(), 2);
        assert!(matches!(watch.seen[0].member, StreamMember::Buffer(_)));
        assert_eq!(watch.seen[0].arrival_ns, 5);
        assert_eq!(
            watch.seen[1].member,
            StreamMember::MarkerRead { looked, memory }
        );
        // The limit counts buffers, and the reading of the last one is kept.
        assert!(watch.streams[0].done);

        // Without --read-markers the stream is asked for no mapping and
        // nothing but the buffer is recorded.
        let mut plain = watch_of(&[87], None);
        assert!(!plain.looks_at.markers && !plain.memory_buffers);
        plain.buffer(87, 5, BufferSeen::default(), None);
        assert_eq!(plain.seen.len(), 1);
    }

    #[test]
    fn a_closed_portal_session_is_recorded_against_every_stream_still_open() {
        let mut watch = watch_of(&[87, 91], None);
        watch.state_changed(91, 5, &StreamState::Paused, &StreamState::Unconnected);
        watch.portal_session_closed(9, "{}");
        let closed: Vec<(u32, &StreamMember)> = watch
            .seen
            .iter()
            .filter(|seen| matches!(seen.member, StreamMember::Closed { .. }))
            .map(|seen| (seen.node_id, &seen.member))
            .collect();
        assert_eq!(closed.len(), 2);
        assert_eq!(
            closed[0],
            (
                91,
                &StreamMember::Closed {
                    how: "stream_unconnected",
                    detail: None
                }
            )
        );
        assert_eq!(
            closed[1],
            (
                87,
                &StreamMember::Closed {
                    how: "portal_session_closed",
                    detail: Some("{}".to_owned())
                }
            )
        );
    }

    #[test]
    fn a_core_error_keeps_what_the_event_carried_and_belongs_to_the_core() {
        let mut watch = watch_of(&[87], None);
        watch.core_error(7, 3, 12, -22, "no permission");
        assert_eq!(
            watch.seen[0],
            Seen {
                node_id: 0,
                arrival_ns: 7,
                member: StreamMember::CoreError {
                    id: 3,
                    seq: 12,
                    res: -22,
                    message: "no permission".to_owned(),
                },
            }
        );
    }

    #[test]
    fn a_data_block_keeps_every_field_of_spa_data_and_its_chunk() {
        let mut chunk = spa_chunk {
            offset: 64,
            size: 14_745_600,
            stride: 10_240,
            flags: 2,
        };
        let raw = spa_data {
            type_: 3,
            flags: 1,
            fd: 31,
            mapoffset: 4096,
            maxsize: 14_745_664,
            data: std::ptr::null_mut(),
            chunk: &raw mut chunk,
        };
        assert_eq!(
            data_block_of(&raw, &chunk),
            DataBlock {
                kind: 3,
                flags: 1,
                fd: 31,
                map_offset: 4096,
                max_size: 14_745_664,
                chunk_offset: 64,
                chunk_size: 14_745_600,
                chunk_stride: 10_240,
                chunk_flags: 2,
            }
        );
    }

    #[test]
    fn a_header_a_region_and_a_cursor_keep_every_field_as_sent() {
        let header = spa_meta_header {
            flags: 1,
            offset: 3,
            pts: 12_871_400_000_000,
            dts_offset: -5,
            seq: 41,
        };
        assert_eq!(
            header_of(&header),
            HeaderMeta {
                flags: 1,
                offset: 3,
                pts: 12_871_400_000_000,
                dts_offset: -5,
                seq: 41,
            }
        );

        let region = spa_region {
            position: spa_point { x: -10, y: 20 },
            size: spa_rectangle {
                width: 300,
                height: 200,
            },
        };
        assert_eq!(
            region_of(&region),
            Region {
                x: -10,
                y: 20,
                width: 300,
                height: 200,
            }
        );

        let cursor = spa_meta_cursor {
            id: 1,
            flags: 0,
            position: spa_point { x: 640, y: 512 },
            hotspot: spa_point { x: 4, y: 4 },
            bitmap_offset: 28,
        };
        let bitmap = spa_meta_bitmap {
            format: 11,
            size: spa_rectangle {
                width: 24,
                height: 24,
            },
            stride: 96,
            offset: 20,
        };
        let with_bitmap = cursor_of(&cursor, Some(&bitmap));
        assert_eq!((with_bitmap.id, with_bitmap.bitmap_offset), (1, 28));
        assert_eq!(with_bitmap.position, (640, 512));
        assert_eq!(with_bitmap.hotspot, (4, 4));
        assert_eq!(
            with_bitmap.bitmap,
            Some(CursorBitmap {
                format: 11,
                width: 24,
                height: 24,
                stride: 96,
                offset: 20,
                image: None,
            })
        );
        assert_eq!(cursor_of(&cursor, None).bitmap, None);

        // An image is its length and its hash, and one whose place could not
        // be said, or that the library gave no bytes for, is not hashed.
        let pixels = vec![0xABu8; 96 * 24];
        let CursorImage::Hashed {
            length,
            sha256,
            took_ns: _,
        } = image_of(Ok(2304), Some(&pixels))
        else {
            panic!("an image that is there is hashed");
        };
        assert_eq!(length, 2304);
        assert_eq!(sha256, crate::fingerprint::sha256_hex(&pixels));
        assert_eq!(
            image_of(Err("no image".to_owned()), Some(&pixels)),
            CursorImage::NotHashed("no image".to_owned())
        );
        assert!(matches!(
            image_of(Ok(2304), None),
            CursorImage::NotHashed(_)
        ));
        assert!(matches!(
            image_of(Ok(4096), Some(&pixels)),
            CursorImage::NotHashed(_)
        ));
    }

    #[test]
    fn the_metadata_sizes_asked_for_are_the_sizes_of_spas_structures() {
        // What the pure half writes as numbers, against the structures of the
        // library this was built with.
        let asked: Vec<Value> = stream_offer::buffer_requirements()
            .iter()
            .map(|bytes| PodDeserializer::deserialize_any_from(bytes).unwrap().1)
            .collect();
        let size_of_meta = |index: usize| {
            let Value::Object(object) = &asked[index] else {
                panic!("a parameter is an object");
            };
            object.properties[1].value.clone()
        };
        assert_eq!(size_of_meta(1), Value::Int(size_of::<spa_meta_header>()));
        assert_eq!(size_of_meta(2), Value::Int(size_of::<spa_region>()));
        assert_eq!(
            size_of_meta(5),
            Value::Int(size_of::<pipewire::spa::sys::spa_meta_videotransform>())
        );
        let region = size_of::<spa_region>();
        assert_eq!(
            size_of_meta(3),
            Value::Choice(ChoiceValue::Int(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Range {
                    default: region * 16,
                    min: region,
                    max: region * 16,
                }
            )))
        );
        let cursor = |side: i32| {
            size_of::<spa_meta_cursor>() + size_of::<spa_meta_bitmap>() + side * side * 4
        };
        assert_eq!(
            size_of_meta(4),
            Value::Choice(ChoiceValue::Int(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Range {
                    default: cursor(64),
                    min: cursor(1),
                    max: cursor(1024),
                }
            )))
        );
    }

    #[test]
    fn libspa_reads_every_parameter_sent_as_the_object_it_is_meant_to_be() {
        use pipewire::spa::sys;

        let accepted = stream_offer::accepted_formats();
        let pods = as_pods(&accepted).unwrap();
        assert_eq!(pods.len(), 8);
        for (pod, bytes) in pods.iter().zip(&accepted) {
            // The whole of the bytes is the POD: Nothing short, nothing over.
            assert_eq!(pod.as_bytes(), bytes.as_slice());
            let (rest, value) = PodDeserializer::deserialize_any_from(bytes).unwrap();
            assert_eq!(rest, [0u8; 0]);
            let Value::Object(format) = value else {
                panic!("a format is an object");
            };
            assert_eq!(format.type_, sys::SPA_TYPE_OBJECT_Format);
            assert_eq!(format.id, sys::SPA_PARAM_EnumFormat);
            assert_eq!(format.properties[0].key, sys::SPA_FORMAT_mediaType);
            assert_eq!(
                format.properties[0].value,
                Value::Id(pipewire::spa::utils::Id(sys::SPA_MEDIA_TYPE_video))
            );
            assert_eq!(
                format.properties[1].value,
                Value::Id(pipewire::spa::utils::Id(sys::SPA_MEDIA_SUBTYPE_raw))
            );
            assert_eq!(format.properties[2].key, sys::SPA_FORMAT_VIDEO_format);
        }

        let pixel_formats: Vec<u32> = stream_offer::PIXEL_FORMATS.to_vec();
        assert_eq!(
            pixel_formats,
            [
                sys::SPA_VIDEO_FORMAT_BGRx,
                sys::SPA_VIDEO_FORMAT_BGRA,
                sys::SPA_VIDEO_FORMAT_RGBx,
                sys::SPA_VIDEO_FORMAT_RGBA
            ]
        );

        // The DMA-BUF half carries the modifier, mandatory and not to be
        // fixed by the consumer.
        let (_, Value::Object(dma_buf)) =
            PodDeserializer::deserialize_any_from(&accepted[0]).unwrap()
        else {
            panic!("a format is an object");
        };
        let modifier = &dma_buf.properties[3];
        assert_eq!(modifier.key, sys::SPA_FORMAT_VIDEO_modifier);
        assert_eq!(
            modifier.flags.bits(),
            sys::SPA_POD_PROP_FLAG_MANDATORY | sys::SPA_POD_PROP_FLAG_DONT_FIXATE
        );
        assert_eq!(
            modifier.value,
            Value::Choice(ChoiceValue::Long(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Enum {
                    default: stream_offer::MODIFIERS[0].cast_signed(),
                    alternatives: stream_offer::MODIFIERS
                        .iter()
                        .map(|modifier| modifier.cast_signed())
                        .collect(),
                }
            )))
        );
    }

    #[test]
    fn libspa_reads_the_answer_to_a_format_as_buffers_and_five_metadata_parameters() {
        use pipewire::spa::sys;

        let requirements = stream_offer::buffer_requirements();
        let (_, Value::Object(buffers)) =
            PodDeserializer::deserialize_any_from(&requirements[0]).unwrap()
        else {
            panic!("a parameter is an object");
        };
        assert_eq!(buffers.type_, sys::SPA_TYPE_OBJECT_ParamBuffers);
        assert_eq!(buffers.id, sys::SPA_PARAM_Buffers);
        assert_eq!(buffers.properties[0].key, sys::SPA_PARAM_BUFFERS_dataType);
        assert_eq!(
            stream_offer::DATA_TYPES_ACCEPTED,
            (1i32 << sys::SPA_DATA_MemPtr)
                | (1i32 << sys::SPA_DATA_MemFd)
                | (1i32 << sys::SPA_DATA_DmaBuf)
        );
        let metas: Vec<u32> = requirements[1..]
            .iter()
            .map(|bytes| {
                let (_, Value::Object(meta)) =
                    PodDeserializer::deserialize_any_from(bytes).unwrap()
                else {
                    panic!("a parameter is an object");
                };
                assert_eq!(meta.type_, sys::SPA_TYPE_OBJECT_ParamMeta);
                assert_eq!(meta.id, sys::SPA_PARAM_Meta);
                assert_eq!(meta.properties[0].key, sys::SPA_PARAM_META_type);
                assert_eq!(meta.properties[1].key, sys::SPA_PARAM_META_size);
                let Value::Id(kind) = meta.properties[0].value else {
                    panic!("a metadata type is an id");
                };
                kind.0
            })
            .collect();
        assert_eq!(
            metas,
            [
                sys::SPA_META_Header,
                sys::SPA_META_VideoCrop,
                sys::SPA_META_VideoDamage,
                sys::SPA_META_Cursor,
                sys::SPA_META_VideoTransform
            ]
        );
    }

    #[test]
    fn the_helper_is_named_in_a_reading_by_its_own_words_and_its_refusal_is_the_reason() {
        use std::os::fd::AsRawFd;

        assert_eq!(marker_read::HELPER_PATH, lamco_dmabuf_read::READ_PATH);

        let at = Ok(RowsAt {
            offset: 0,
            size: 4096,
            stride: 64,
            height: 64,
        });
        // A descriptor that is no DMA-BUF, which is what a file is: The
        // helper refuses it, and maps nothing.
        let file = tempfile::tempfile().unwrap();
        let of_file = lamco_dmabuf_read::Reported {
            raw: i64::from(file.as_raw_fd()),
            max_size: 4096,
        };
        let why = copy_through_helper(&file, of_file, &at, 0..64).unwrap_err();
        assert!(
            why.starts_with(
                "the instrument's DMA-BUF helper did not read it: the descriptor is not a DMA-BUF"
            ),
            "{why}"
        );
        // A block with no descriptor, as the helper says it.
        let holder = ();
        let none = lamco_dmabuf_read::Reported {
            raw: -1,
            max_size: 0,
        };
        assert_eq!(
            copy_through_helper(&holder, none, &at, 0..64).unwrap_err(),
            "the instrument's DMA-BUF helper did not read it: -1 is not a file descriptor"
        );
        // Rows whose place could not be said are not asked of the helper.
        let nowhere = Err("the chunk's stride is 0".to_owned());
        assert_eq!(
            copy_through_helper(&file, of_file, &nowhere, 0..64).unwrap_err(),
            "the chunk's stride is 0"
        );
    }

    #[test]
    fn the_parameter_the_chosen_format_arrives_as_is_spas_format() {
        assert_eq!(PARAM_FORMAT, ParamType::Format.as_raw());
    }

    #[test]
    fn bytes_that_are_not_a_whole_pod_are_refused_before_they_are_sent() {
        let short = vec![vec![0u8; 4]];
        assert!(as_pods(&short).is_err());
        // A header that promises more body than follows.
        let mut cut = stream_offer::accepted_formats().remove(0);
        cut.truncate(cut.len() - 8);
        assert!(as_pods(&[cut]).is_err());
    }
}
