//! The `PipeWire` client behind the two audio streams: One that listens on a
//! sink's monitor, and one that plays the marker into a sink.
//!
//! Both connect to the session's `PipeWire` daemon as any program does, make
//! one stream, offer one format, and record what happens: Each change of
//! state, each parameter the stream settles on, each buffer with the time
//! the instrument handled it and the stream's own time report, and the link
//! the session manager made, which says which node the stream was connected
//! to. Each sink of the graph is also asked for the formats it enumerates.
//!
//! The stream that listens maps its buffers, since the marker is looked for
//! in the samples. Each buffer's samples are copied out, handed to a thread
//! that runs the detector, and let go there: The thread keeps one marker's
//! length of them and nothing reaches a record but the offsets it finds. The
//! detector runs beside the loop and not in it, so that the time a buffer is
//! stamped with never waits on the search.
//!
//! The stream that plays writes what `marker::Playhead` gives it into each
//! buffer the graph asks for, and stops when the run is over.
//!
//! What the client library's safe interface does not reach, and this crate
//! forbids unsafe code: The graph's position (`spa_io_position`), which a
//! stream is handed as a raw pointer, and `pw_stream_get_nsec`, which has no
//! binding. The stream's time report, `pw_stream_get_time_n`, is read whole.
//!
//! `PipeWire`'s objects belong to the thread that runs their loop, so each of
//! [`listen`] and [`play`] blocks, and the caller gives it a thread. What a
//! member is as a record is `dissect::audio::stream_members`, and the marker
//! is `dissect::audio::marker`. Built against libpipewire 1.4.2.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use pipewire::buffer::Buffer;
use pipewire::context::ContextRc;
use pipewire::main_loop::{MainLoopRc, MainLoopWeak};
use pipewire::node::{Node, NodeListener};
use pipewire::properties::PropertiesBox;
use pipewire::spa::buffer::Data;
use pipewire::spa::buffer::meta::MetaHeader;
use pipewire::spa::param::ParamType;
use pipewire::spa::utils::Direction;
use pipewire::stream::{Stream, StreamFlags, StreamListener, StreamRc, StreamState};
use pipewire::types::ObjectType;

use super::Fault;
use super::screen_cast_stream::{
    as_pods, data_block_of, ending_of, failed, header_of, state_words,
};
use crate::dissect::audio::marker::{self, BYTES_PER_SAMPLE, Detection, Detector, Playhead};
use crate::dissect::audio::stream_members::{
    self, AudioMember, BufferHeard, BufferPlayed, Seen, Session, StreamTime, TimeRead,
};
use crate::dissect::capture::pipewire_stream::DataBlock;
use crate::timing::monotonic_now_ns;

/// The names the instrument's streams carry in the `PipeWire` graph.
const LISTEN_NAME: &str = "dsisee-audio-monitor";
const PLAY_NAME: &str = "dsido-audio-marker";

/// The id of the core, which stands for the connection in a core error.
const CORE_ID: u32 = 0;

/// `SPA_PARAM_Format`: The parameter a stream's chosen format arrives as.
const PARAM_FORMAT: u32 = 4;

/// The bytes from one frame to the next in what is written: One 32-bit
/// sample, as `spa_chunk` holds a stride.
const STRIDE: i32 = 4;

/// How much longer than its schedule a run of the play stream may take
/// before it is ended: The time a stream needs to be linked and started.
const PLAY_GRACE: Duration = Duration::from_secs(5);

/// Where a stream is pointed, and what it asks of the graph.
#[derive(Debug, Clone, Default)]
pub(crate) struct Aim {
    /// A node, by its id or its name. Nothing is the default sink.
    pub node: Option<String>,
    /// The buffer size to ask the graph for, in frames (`node.latency`).
    /// Nothing leaves it to the graph.
    pub latency_frames: Option<u32>,
}

/// The caller's end of the way to stop a stream from outside its thread.
pub(crate) struct Stopper(pipewire::channel::Sender<()>);

impl Stopper {
    /// End the stream now. What was seen until then is handed back.
    pub(crate) fn end_now(&self) {
        // A run that has already ended has nobody listening.
        let _ = self.0.send(());
    }
}

/// The stream's end of it.
pub(crate) struct StopSignal(pipewire::channel::Receiver<()>);

pub(crate) fn stop_channel() -> (Stopper, StopSignal) {
    let (sender, receiver) = pipewire::channel::channel();
    (Stopper(sender), StopSignal(receiver))
}

/// The thread that looks for the marker, and the way samples reach it.
struct Listening {
    samples: mpsc::Sender<Vec<f32>>,
    detector: JoinHandle<Vec<Detection>>,
}

/// An object of the graph, as the registry announces one.
type Announced<'a> = pipewire::registry::GlobalObject<&'a pipewire::spa::utils::dict::DictRef>;

/// A link of the graph, as the registry announced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Link {
    id: u32,
    output_node: u32,
    input_node: u32,
}

/// What the callbacks of one run share. They all run on the loop's thread,
/// one at a time, and none holds this across a call into `PipeWire`.
struct Watch {
    seen: Vec<Seen>,
    /// The stream's own node, once it has one.
    node_id: Option<u32>,
    main_loop: MainLoopWeak,
    /// Each node the registry announced: Its name and its class.
    nodes: HashMap<u32, (Option<String>, Option<String>)>,
    links: Vec<Link>,
    /// The links already recorded.
    reported: Vec<u32>,
    /// Frames heard so far.
    frames: u64,
    channels: usize,
    listening: Option<Listening>,
    /// Why the samples are not looked at, when they are not.
    not_listening: Option<String>,
    /// What is played, for the stream that plays.
    playhead: Option<Playhead>,
}

impl Watch {
    fn new(main_loop: &MainLoopRc, playhead: Option<Playhead>) -> Self {
        Self {
            seen: Vec::new(),
            node_id: None,
            main_loop: main_loop.downgrade(),
            nodes: HashMap::new(),
            links: Vec::new(),
            reported: Vec::new(),
            frames: 0,
            channels: 1,
            listening: None,
            not_listening: None,
            playhead,
        }
    }

    fn note(&mut self, arrival_ns: u64, member: AudioMember) {
        self.seen.push(Seen { arrival_ns, member });
    }

    fn quit(&self) {
        if let Some(main_loop) = self.main_loop.upgrade() {
            main_loop.quit();
        }
    }

    fn state_changed(&mut self, arrival_ns: u64, old: &StreamState, new: &StreamState) {
        let (new_name, error) = state_words(new);
        self.note(
            arrival_ns,
            AudioMember::StateChanged {
                old: state_words(old).0.to_owned(),
                new: new_name.to_owned(),
                error: error.clone(),
            },
        );
        if let Some(how) = ending_of(new) {
            self.note(arrival_ns, AudioMember::Closed { how, detail: error });
            self.quit();
        }
    }

    fn core_error(&mut self, arrival_ns: u64, id: u32, seq: i32, res: i32, message: &str) {
        self.note(
            arrival_ns,
            AudioMember::CoreError {
                id,
                seq,
                res,
                message: message.to_owned(),
            },
        );
        // An error on the core is an error of the connection. One on another
        // proxy reaches its stream as a change of state.
        if id == CORE_ID {
            self.quit();
        }
    }

    /// The time the run was given is up. A stream that plays ends by itself,
    /// so one that the limit ends did not get through its run.
    fn limit_reached(&mut self, arrival_ns: u64) {
        if self.playhead.is_some() {
            self.note(
                arrival_ns,
                AudioMember::Closed {
                    how: "run_not_finished",
                    detail: Some(
                        "the graph did not ask for all of the run's buffers in the time the run \
                         takes and five seconds more"
                            .to_owned(),
                    ),
                },
            );
        }
        self.quit();
    }

    /// Take in an object the registry announced: A link is kept, and recorded
    /// when it has the stream's node at one end; a node's name and class are
    /// kept for the links that name it. Whether the object is a sink, whose
    /// formats are then asked for.
    fn announced(&mut self, arrival_ns: u64, global: &Announced<'_>) -> bool {
        if global.type_ == ObjectType::Link {
            let ends =
                node_named(global, "link.output.node").zip(node_named(global, "link.input.node"));
            if let Some((output_node, input_node)) = ends {
                self.links.push(Link {
                    id: global.id,
                    output_node,
                    input_node,
                });
                self.report_links(arrival_ns);
            }
            return false;
        }
        if global.type_ != ObjectType::Node {
            return false;
        }
        let property = |key: &str| {
            global
                .props
                .and_then(|props| props.get(key))
                .map(str::to_owned)
        };
        let class = property("media.class");
        let is_sink = matches!(class.as_deref(), Some("Audio/Sink" | "Audio/Duplex"));
        self.nodes.insert(global.id, (property("node.name"), class));
        is_sink
    }

    /// What the run saw, with what the detector found. The detector ends
    /// when nothing more can arrive, and hands back what it found once it has
    /// looked at every sample it was sent.
    fn session(&mut self) -> Session {
        let detections = match (self.listening.take(), self.not_listening.take()) {
            (Some(listening), _) => {
                drop(listening.samples);
                Some(listening.detector.join().map_err(|_| {
                    "the thread that looks for the marker ended in a panic".to_owned()
                }))
            }
            (None, Some(why)) => Some(Err(why)),
            (None, None) => None,
        };
        Session {
            node_id: self.node_id,
            seen: std::mem::take(&mut self.seen),
            detections,
        }
    }

    /// Record each link that has the stream's node at one end and is not
    /// recorded yet.
    fn report_links(&mut self, arrival_ns: u64) {
        let Some(own) = self.node_id else {
            return;
        };
        let fresh: Vec<Link> = self
            .links
            .iter()
            .filter(|link| link.output_node == own || link.input_node == own)
            .filter(|link| !self.reported.contains(&link.id))
            .copied()
            .collect();
        for link in fresh {
            let peer_node = if link.output_node == own {
                link.input_node
            } else {
                link.output_node
            };
            let (peer_name, peer_class) = self.nodes.get(&peer_node).cloned().unwrap_or_default();
            self.reported.push(link.id);
            self.note(
                arrival_ns,
                AudioMember::Linked {
                    link_id: link.id,
                    output_node: link.output_node,
                    input_node: link.input_node,
                    peer_node,
                    peer_name,
                    peer_class,
                },
            );
        }
    }

    /// The stream settled on a format: Start looking for the marker in its
    /// samples, or say why they are not looked at. A stream that settles
    /// again keeps what the first format decided.
    fn format_chosen(&mut self, param: &[u8]) {
        if self.listening.is_some() || self.not_listening.is_some() || self.playhead.is_some() {
            return;
        }
        let Some(chosen) = stream_members::chosen_format(param) else {
            self.not_listening = Some(
                "the format the stream settled on does not say its sample format, rate and \
                 channels"
                    .to_owned(),
            );
            return;
        };
        if let Some(why) = stream_members::not_listened_to(chosen) {
            self.not_listening = Some(why);
            return;
        }
        match Detector::for_rate(chosen.rate) {
            Err(why) => self.not_listening = Some(why),
            Ok(mut detector) => {
                self.channels = chosen.channels as usize;
                let (samples, arriving) = mpsc::channel::<Vec<f32>>();
                let detector = std::thread::spawn(move || {
                    for block in arriving {
                        detector.feed(&block);
                    }
                    detector.finish()
                });
                self.listening = Some(Listening { samples, detector });
            }
        }
    }

    fn heard(&mut self, arrival_ns: u64, mut buffer: BufferHeard, bytes: Option<&[u8]>) {
        buffer.frames = frames_in(buffer.datas.first(), self.channels);
        buffer.first_frame = self.frames;
        self.frames += buffer.frames;
        if let Some(listening) = &self.listening {
            // A buffer whose memory was not mapped is fed as silence, so
            // that the frames the detector counts stay the stream's.
            let mut mono =
                bytes.map_or_else(Vec::new, |bytes| marker::mono_of(bytes, self.channels));
            mono.resize(usize::try_from(buffer.frames).unwrap_or(0), 0.0);
            // The thread ends only when this end is dropped.
            let _ = listening.samples.send(mono);
        }
        self.note(arrival_ns, AudioMember::Heard(buffer));
    }
}

/// The frames a buffer carried: Its first block's chunk size over the
/// stride, or over the size of one frame where the producer set no stride.
fn frames_in(block: Option<&DataBlock>, channels: usize) -> u64 {
    let Some(block) = block else {
        return 0;
    };
    let frame = u32::try_from(block.chunk_stride)
        .ok()
        .filter(|stride| *stride > 0)
        .unwrap_or((BYTES_PER_SAMPLE * channels.max(1)) as u32);
    u64::from(block.chunk_size / frame)
}

/// Where a chunk's bytes are in its block's memory: From the offset, wrapped
/// into the block as `PipeWire`'s own clients wrap it, for the chunk's size
/// or as much of it as the block holds.
fn chunk_range(offset: u32, size: u32, mapped: usize) -> std::ops::Range<usize> {
    if mapped == 0 {
        return 0..0;
    }
    let start = offset as usize % mapped;
    start..start + (size as usize).min(mapped - start)
}

/// How many frames to write into a buffer that has room for `capacity`,
/// when the graph asked for `wanted`. Zero is no hint, and the buffer is
/// then filled.
fn frames_to_write(wanted: u64, capacity: usize) -> usize {
    match usize::try_from(wanted) {
        Ok(wanted) if wanted > 0 => wanted.min(capacity),
        _ => capacity,
    }
}

/// The stream's own account of where it is.
fn time_of(stream: &Stream) -> TimeRead {
    match stream.time() {
        Ok(time) => TimeRead::Read(StreamTime {
            now: time.now(),
            rate_num: time.rate().num,
            rate_denom: time.rate().denom,
            ticks: time.ticks(),
            delay: time.delay(),
            queued: time.queued(),
            buffered: time.buffered(),
            queued_buffers: time.queued_buffers(),
            avail_buffers: time.avail_buffers(),
        }),
        Err(error) => TimeRead::NotRead(format!("pw_stream_get_time_n failed: {error}")),
    }
}

/// The description of each data block of a buffer that has a chunk.
fn blocks_of(buffer: &mut Buffer<'_>) -> Vec<DataBlock> {
    buffer
        .datas_mut()
        .iter()
        .filter(|data| !data.as_raw().chunk.is_null())
        .map(|data| data_block_of(data.as_raw(), data.chunk().as_raw()))
        .collect()
}

/// Dequeue each waiting buffer of the stream that listens: Its description
/// is recorded and its samples go to the detector.
fn hear(stream: &Stream, watch: &Shared) {
    while let Some(mut buffer) = stream.dequeue_buffer() {
        let arrival_ns = monotonic_now_ns();
        let time = time_of(stream);
        let header = buffer
            .find_meta::<MetaHeader>()
            .map(|meta| header_of(meta.as_raw()));
        let datas = blocks_of(&mut buffer);
        let heard = BufferHeard {
            datas,
            header,
            frames: 0,
            first_frame: 0,
            time,
        };
        let first = heard
            .datas
            .first()
            .map(|block| (block.chunk_offset, block.chunk_size));
        let bytes = buffer
            .datas_mut()
            .first_mut()
            .filter(|data| !data.as_raw().chunk.is_null())
            .and_then(Data::data)
            .zip(first)
            .map(|(mapped, (offset, size))| {
                let mapped: &[u8] = mapped;
                &mapped[chunk_range(offset, size, mapped.len())]
            });
        watch.borrow_mut().heard(arrival_ns, heard, bytes);
        // Back to the graph once its samples have been copied out.
        drop(buffer);
    }
}

/// What one buffer of the stream that plays was filled with.
struct Filled {
    block: DataBlock,
    frames: u64,
    first_frame: u64,
    marker: Option<marker::MarkerPart>,
}

/// Fill a buffer's first block from the playhead and set its chunk. Nothing
/// when the block has no chunk or its memory is not mapped.
fn fill(data: &mut Data, wanted: u64, playhead: &mut Playhead) -> Option<Filled> {
    if data.as_raw().chunk.is_null() {
        return None;
    }
    let first_frame = playhead.written();
    let room = data.data()?;
    let frames = frames_to_write(wanted, room.len() / BYTES_PER_SAMPLE);
    let marker = playhead.fill(&mut room[..frames * BYTES_PER_SAMPLE]);
    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = STRIDE;
    *chunk.size_mut() = (frames * BYTES_PER_SAMPLE) as u32;
    Some(Filled {
        block: data_block_of(data.as_raw(), data.chunk().as_raw()),
        frames: frames as u64,
        first_frame,
        marker,
    })
}

/// Answer the graph's request for sound: One buffer, filled from the
/// playhead. The run ends with the buffer that completes it.
fn write_next(stream: &Stream, watch: &Shared) {
    let requested_ns = monotonic_now_ns();
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let wanted = buffer.requested();
    let filled = buffer.datas_mut().first_mut().and_then(|data| {
        let mut watch = watch.borrow_mut();
        fill(data, wanted, watch.playhead.as_mut()?)
    });
    let time = time_of(stream);
    let written_ns = monotonic_now_ns();
    // Queued for the graph before anything else is done.
    drop(buffer);

    let mut watch = watch.borrow_mut();
    let Some(filled) = filled else {
        watch.note(
            requested_ns,
            AudioMember::Closed {
                how: "buffer_not_writable",
                detail: Some(
                    "the graph handed over a buffer with no mapped memory to write into".to_owned(),
                ),
            },
        );
        watch.quit();
        return;
    };
    watch.note(
        requested_ns,
        AudioMember::Played(BufferPlayed {
            datas: vec![filled.block],
            requested_frames: wanted,
            frames: filled.frames,
            first_frame: filled.first_frame,
            written_ns,
            time,
            marker: filled.marker,
        }),
    );
    if watch.playhead.as_ref().is_some_and(Playhead::done) {
        watch.quit();
    }
}

/// Answer a chosen format with the metadata the stream that listens takes,
/// and say what was sent.
fn answer_format(stream: &Stream) -> AudioMember {
    let params = stream_members::buffer_requirements();
    let error = match as_pods(&params) {
        Ok(mut pods) => stream
            .update_params(&mut pods)
            .err()
            .map(|error| error.to_string()),
        Err(fault) => Some(fault.to_string()),
    };
    AudioMember::UpdateParams { params, error }
}

type Shared = Rc<RefCell<Watch>>;

/// Which way a stream runs, and what follows from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// From a sink's monitor into the instrument.
    Listen,
    /// From the instrument into a sink.
    Play,
}

/// The properties a stream is made with, as they are recorded and as they
/// are set.
fn stream_properties(way: Way, aim: &Aim) -> Vec<(String, String)> {
    let mut properties = vec![
        ("media.type".to_owned(), "Audio".to_owned()),
        (
            "media.category".to_owned(),
            match way {
                Way::Listen => "Capture",
                Way::Play => "Playback",
            }
            .to_owned(),
        ),
        ("media.role".to_owned(), "Music".to_owned()),
    ];
    if way == Way::Listen {
        // What makes a capture stream record a sink: It is linked to the
        // sink's monitor ports and not to a source.
        properties.push(("stream.capture.sink".to_owned(), "true".to_owned()));
    }
    // A node named by a number is handed to the connection as its target; a
    // name is what `target.object` takes.
    if let Some(name) = aim
        .node
        .as_deref()
        .filter(|node| node.parse::<u32>().is_err())
    {
        properties.push(("target.object".to_owned(), name.to_owned()));
    }
    if let Some(frames) = aim.latency_frames {
        properties.push((
            "node.latency".to_owned(),
            format!("{frames}/{}", marker::RATE),
        ));
    }
    properties
}

/// One stream, with its listener registered and its connection asked for.
/// The listener is first in the pair so that it is dropped first.
fn connect_stream(
    core: &pipewire::core::CoreRc,
    way: Way,
    aim: &Aim,
    watch: &Shared,
) -> Result<(StreamListener<()>, StreamRc), Fault> {
    let listed = stream_properties(way, aim);
    let mut properties = PropertiesBox::new();
    for (key, value) in &listed {
        properties.insert(key.as_str(), value.as_str());
    }
    let name = match way {
        Way::Listen => LISTEN_NAME,
        Way::Play => PLAY_NAME,
    };
    let stream = StreamRc::new(core.clone(), name, properties)
        .map_err(failed("creating the audio stream"))?;

    let listener = stream
        .add_local_listener_with_user_data(())
        .state_changed({
            let watch = Rc::clone(watch);
            move |stream, (), old, new| {
                let arrival_ns = monotonic_now_ns();
                let connected = matches!(new, StreamState::Paused | StreamState::Streaming);
                let node_id = connected.then(|| stream.node_id());
                let mut watch = watch.borrow_mut();
                watch.state_changed(arrival_ns, &old, &new);
                if let Some(node_id) = node_id.filter(|id| *id != u32::MAX) {
                    watch.node_id = Some(node_id);
                    watch.report_links(arrival_ns);
                }
            }
        })
        .param_changed({
            let watch = Rc::clone(watch);
            move |stream, (), id, param| {
                let arrival_ns = monotonic_now_ns();
                let bytes = param.map(|pod| pod.as_bytes().to_vec());
                let chosen = bytes.as_deref().filter(|_| id == PARAM_FORMAT);
                if let Some(chosen) = chosen {
                    watch.borrow_mut().format_chosen(chosen);
                }
                // Only the stream that listens has a use for the header: What
                // it plays, the instrument stamps itself.
                let answer = chosen.is_some() && way == Way::Listen;
                watch
                    .borrow_mut()
                    .note(arrival_ns, AudioMember::ParamChanged { id, param: bytes });
                if answer {
                    let requested_ns = monotonic_now_ns();
                    let answered = answer_format(stream);
                    watch.borrow_mut().note(requested_ns, answered);
                }
            }
        })
        .process({
            let watch = Rc::clone(watch);
            move |stream, ()| match way {
                Way::Listen => hear(stream, &watch),
                Way::Play => write_next(stream, &watch),
            }
        })
        .register()
        .map_err(failed("listening to the audio stream"))?;

    let accepted = stream_members::accepted_formats();
    let mut pods = as_pods(&accepted)?;
    let (direction, word) = match way {
        Way::Listen => (Direction::Input, "input"),
        Way::Play => (Direction::Output, "output"),
    };
    watch.borrow_mut().note(
        monotonic_now_ns(),
        AudioMember::Connect {
            direction: word,
            target: aim.node.clone(),
            properties: listed,
            accepted: accepted.clone(),
        },
    );
    let target_id = aim
        .node
        .as_deref()
        .and_then(|node| node.parse::<u32>().ok());
    stream
        .connect(
            direction,
            target_id,
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
            &mut pods,
        )
        .map_err(failed("connecting the audio stream"))?;
    Ok((listener, stream))
}

/// Bind a sink's node and ask it for the formats it enumerates. Each answer
/// is a `param` event of the node.
fn enumerate_formats(
    registry: &pipewire::registry::Registry,
    global: &Announced<'_>,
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
                watch.borrow_mut().note(
                    arrival_ns,
                    AudioMember::NodeParam {
                        node_id,
                        id: id.as_raw(),
                        index,
                        param: param.as_bytes().to_vec(),
                    },
                );
            }
        })
        .register();
    node.enum_params(0, Some(ParamType::EnumFormat), 0, u32::MAX);
    Some((listener, node))
}

/// A node id a link's properties name.
fn node_named(global: &Announced<'_>, key: &str) -> Option<u32> {
    global.props?.get(key)?.parse().ok()
}

/// Run one stream until it ends: When `limit` runs out, when the stream
/// ends or the connection reports an error, when the playhead is done, or
/// when the caller says so.
fn run(
    way: Way,
    aim: &Aim,
    limit: Duration,
    playhead: Option<Playhead>,
    stop: StopSignal,
) -> Result<Session, Fault> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None).map_err(failed("creating the PipeWire loop"))?;
    let context =
        ContextRc::new(&main_loop, None).map_err(failed("creating the PipeWire context"))?;
    let core = context.connect_rc(None).map_err(|error| {
        Fault::not_available(format!(
            "no PipeWire daemon could be connected to in this session: {error}"
        ))
    })?;

    let watch: Shared = Rc::new(RefCell::new(Watch::new(&main_loop, playhead)));

    let _core_listener = core
        .add_listener_local()
        .error({
            let watch = Rc::clone(&watch);
            move |id, seq, res, message| {
                let arrival_ns = monotonic_now_ns();
                watch
                    .borrow_mut()
                    .core_error(arrival_ns, id, seq, res, message);
            }
        })
        .register();

    let registry = core
        .get_registry_rc()
        .map_err(failed("getting the PipeWire registry"))?;
    let sinks: Rc<RefCell<Vec<(NodeListener, Node)>>> = Rc::default();
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let registry = registry.downgrade();
            let watch = Rc::clone(&watch);
            let sinks = Rc::clone(&sinks);
            move |global| {
                let arrival_ns = monotonic_now_ns();
                if !watch.borrow_mut().announced(arrival_ns, global) {
                    return;
                }
                let Some(registry) = registry.upgrade() else {
                    return;
                };
                if let Some(bound) = enumerate_formats(&registry, global, &watch) {
                    sinks.borrow_mut().push(bound);
                }
            }
        })
        .register();

    let stream = connect_stream(&core, way, aim, &watch)?;

    let timer = main_loop.loop_().add_timer({
        let watch = Rc::clone(&watch);
        move |_expirations| watch.borrow_mut().limit_reached(monotonic_now_ns())
    });
    // A timer set to zero is a timer switched off, and the loop would not end.
    timer
        .update_timer(Some(limit.max(Duration::from_millis(1))), None)
        .into_result()
        .map_err(|error| Fault::failed(format!("setting the stream's time limit: {error}")))?;

    let _stop = stop.0.attach(main_loop.loop_(), {
        let main_loop = main_loop.downgrade();
        move |()| {
            if let Some(main_loop) = main_loop.upgrade() {
                main_loop.quit();
            }
        }
    });

    main_loop.run();

    // The listeners go before the stream and the nodes they listen to, and
    // those before the registry and the core.
    drop(stream);
    sinks.borrow_mut().clear();
    Ok(watch.borrow_mut().session())
}

/// Listen on a sink's monitor for `duration`, and hand back everything seen
/// in the order it was seen, with the markers found in the samples.
///
/// This blocks its thread for the length of the run.
pub(crate) fn listen(aim: &Aim, duration: Duration, stop: StopSignal) -> Result<Session, Fault> {
    run(Way::Listen, aim, duration, None, stop)
}

/// Play what `playhead` holds into a sink, and hand back everything seen and
/// written. `length` is how long the run takes when the graph asks for its
/// buffers without a pause.
///
/// This blocks its thread for the length of the run.
pub(crate) fn play(
    aim: &Aim,
    playhead: Playhead,
    length: Duration,
    stop: StopSignal,
) -> Result<Session, Fault> {
    run(Way::Play, aim, length + PLAY_GRACE, Some(playhead), stop)
}

#[cfg(test)]
mod tests {
    use pipewire::spa::pod::Value;
    use pipewire::spa::pod::deserialize::PodDeserializer;
    use pipewire::spa::sys;

    use super::*;
    use crate::dissect::audio::marker::Schedule;
    use crate::dissect::audio::stream_members::sample;
    use crate::dissect::capture::spa_pod;

    fn watch_of(playhead: Option<Playhead>) -> Watch {
        pipewire::init();
        // A loop that is gone by the time anything asks it to quit, so that
        // quitting is nothing.
        Watch::new(&MainLoopRc::new(None).unwrap(), playhead)
    }

    #[test]
    fn libspa_reads_the_format_offered_as_mono_float_audio_at_the_markers_rate() {
        let accepted = stream_members::accepted_formats();
        let pods = as_pods(&accepted).unwrap();
        assert_eq!(pods.len(), 1);
        assert_eq!(pods[0].as_bytes(), accepted[0].as_slice());
        let (rest, Value::Object(format)) =
            PodDeserializer::deserialize_any_from(&accepted[0]).unwrap()
        else {
            panic!("a format is an object");
        };
        assert_eq!(rest, [0u8; 0]);
        assert_eq!(format.type_, sys::SPA_TYPE_OBJECT_Format);
        assert_eq!(format.id, sys::SPA_PARAM_EnumFormat);
        let keys: Vec<u32> = format.properties.iter().map(|p| p.key).collect();
        assert_eq!(
            keys,
            [
                sys::SPA_FORMAT_mediaType,
                sys::SPA_FORMAT_mediaSubtype,
                sys::SPA_FORMAT_AUDIO_format,
                sys::SPA_FORMAT_AUDIO_rate,
                sys::SPA_FORMAT_AUDIO_channels,
                sys::SPA_FORMAT_AUDIO_position,
            ]
        );
        let id = |raw: u32| Value::Id(pipewire::spa::utils::Id(raw));
        assert_eq!(format.properties[0].value, id(sys::SPA_MEDIA_TYPE_audio));
        assert_eq!(format.properties[1].value, id(sys::SPA_MEDIA_SUBTYPE_raw));
        assert_eq!(format.properties[2].value, id(sys::SPA_AUDIO_FORMAT_F32_LE));
        assert_eq!(format.properties[3].value, Value::Int(48_000));
        assert_eq!(format.properties[4].value, Value::Int(1));
        assert_eq!(spa_pod::AUDIO_CHANNEL_MONO, sys::SPA_AUDIO_CHANNEL_MONO);
        assert_eq!(spa_pod::AUDIO_FORMAT_F32_LE, sys::SPA_AUDIO_FORMAT_F32_LE);
    }

    #[test]
    fn the_names_given_to_audio_formats_and_channels_are_spas() {
        let parsed = |raw: u32, key: u32| {
            let pod = spa_pod::bytes::object(
                spa_pod::OBJECT_FORMAT,
                4,
                &[(key, 0, spa_pod::bytes::id(raw))],
            );
            let value = spa_pod::parse(&pod);
            value.get("properties").unwrap().as_list().unwrap()[0]
                .at(&["value", "name"])
                .and_then(crate::record::Native::as_str)
                .map(str::to_owned)
        };
        for (raw, name) in [
            (sys::SPA_AUDIO_FORMAT_S8, "S8"),
            (sys::SPA_AUDIO_FORMAT_S16_LE, "S16_LE"),
            (sys::SPA_AUDIO_FORMAT_S24_32_LE, "S24_32_LE"),
            (sys::SPA_AUDIO_FORMAT_S32_LE, "S32_LE"),
            (sys::SPA_AUDIO_FORMAT_S24_LE, "S24_LE"),
            (sys::SPA_AUDIO_FORMAT_F32_BE, "F32_BE"),
            (sys::SPA_AUDIO_FORMAT_F64_LE, "F64_LE"),
            (sys::SPA_AUDIO_FORMAT_ALAW, "ALAW"),
            (sys::SPA_AUDIO_FORMAT_U8P, "U8P"),
            (sys::SPA_AUDIO_FORMAT_F32P, "F32P"),
            (sys::SPA_AUDIO_FORMAT_S8P, "S8P"),
        ] {
            assert_eq!(
                parsed(raw, sys::SPA_FORMAT_AUDIO_format).as_deref(),
                Some(name)
            );
        }
        for (raw, name) in [
            (sys::SPA_AUDIO_CHANNEL_MONO, "MONO"),
            (sys::SPA_AUDIO_CHANNEL_FL, "FL"),
            (sys::SPA_AUDIO_CHANNEL_FR, "FR"),
            (sys::SPA_AUDIO_CHANNEL_LFE, "LFE"),
            (sys::SPA_AUDIO_CHANNEL_RR, "RR"),
            (sys::SPA_AUDIO_CHANNEL_TRR, "TRR"),
            (sys::SPA_AUDIO_CHANNEL_BRC, "BRC"),
        ] {
            assert_eq!(
                parsed(raw, sys::SPA_FORMAT_AUDIO_position).as_deref(),
                Some(name)
            );
        }
        assert_eq!(spa_pod::FORMAT_AUDIO_RATE, sys::SPA_FORMAT_AUDIO_rate);
        assert_eq!(
            spa_pod::FORMAT_AUDIO_CHANNELS,
            sys::SPA_FORMAT_AUDIO_channels
        );
    }

    #[test]
    fn libspa_reads_the_answer_to_a_format_as_the_header_metadata() {
        let requirements = stream_members::buffer_requirements();
        assert_eq!(requirements.len(), 1);
        let (_, Value::Object(meta)) =
            PodDeserializer::deserialize_any_from(&requirements[0]).unwrap()
        else {
            panic!("a parameter is an object");
        };
        assert_eq!(meta.type_, sys::SPA_TYPE_OBJECT_ParamMeta);
        assert_eq!(meta.id, sys::SPA_PARAM_Meta);
        assert_eq!(
            meta.properties[0].value,
            Value::Id(pipewire::spa::utils::Id(sys::SPA_META_Header))
        );
        assert_eq!(
            meta.properties[1].value,
            Value::Int(i32::try_from(std::mem::size_of::<sys::spa_meta_header>()).unwrap())
        );
        assert_eq!(PARAM_FORMAT, ParamType::Format.as_raw());
    }

    #[test]
    fn a_stream_is_made_with_the_properties_its_way_and_its_aim_need() {
        let has = |properties: &[(String, String)], key: &str| {
            properties
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        };
        let default = stream_properties(Way::Listen, &Aim::default());
        assert_eq!(has(&default, "media.category").as_deref(), Some("Capture"));
        assert_eq!(
            has(&default, "stream.capture.sink").as_deref(),
            Some("true")
        );
        assert_eq!(has(&default, "target.object"), None);
        assert_eq!(has(&default, "node.latency"), None);
        assert_eq!(*pipewire::keys::STREAM_CAPTURE_SINK, "stream.capture.sink");
        assert_eq!(*pipewire::keys::TARGET_OBJECT, "target.object");
        assert_eq!(*pipewire::keys::NODE_LATENCY, "node.latency");
        assert_eq!(*pipewire::keys::MEDIA_CATEGORY, "media.category");

        let named = Aim {
            node: Some("alsa_output.example".to_owned()),
            latency_frames: Some(256),
        };
        let playing = stream_properties(Way::Play, &named);
        assert_eq!(has(&playing, "media.category").as_deref(), Some("Playback"));
        assert_eq!(has(&playing, "stream.capture.sink"), None);
        assert_eq!(
            has(&playing, "target.object").as_deref(),
            Some("alsa_output.example")
        );
        assert_eq!(has(&playing, "node.latency").as_deref(), Some("256/48000"));

        // A number is a node id, which goes to the connection and into no
        // property.
        let by_id = Aim {
            node: Some("57".to_owned()),
            latency_frames: None,
        };
        assert_eq!(
            has(&stream_properties(Way::Play, &by_id), "target.object"),
            None
        );
    }

    #[test]
    fn a_link_is_recorded_once_the_streams_own_node_is_known_and_only_when_it_is_an_end() {
        let mut watch = watch_of(None);
        watch.nodes.insert(
            48,
            (
                Some("alsa_output.example".to_owned()),
                Some("Audio/Sink".to_owned()),
            ),
        );
        watch.links.push(Link {
            id: 140,
            output_node: 48,
            input_node: 112,
        });
        watch.links.push(Link {
            id: 141,
            output_node: 71,
            input_node: 48,
        });
        watch.report_links(5);
        assert_eq!(watch.seen.len(), 0);

        watch.node_id = Some(112);
        watch.report_links(6);
        watch.report_links(7);
        assert_eq!(watch.seen.len(), 1);
        assert_eq!(
            watch.seen[0],
            Seen {
                arrival_ns: 6,
                member: AudioMember::Linked {
                    link_id: 140,
                    output_node: 48,
                    input_node: 112,
                    peer_node: 48,
                    peer_name: Some("alsa_output.example".to_owned()),
                    peer_class: Some("Audio/Sink".to_owned()),
                },
            }
        );
    }

    #[test]
    fn buffers_heard_are_counted_in_frames_from_zero_and_their_samples_reach_the_detector() {
        let mut watch = watch_of(None);
        watch.format_chosen(&stream_members::accepted_formats()[0]);
        assert!(watch.listening.is_some());

        let marker = marker::samples(-40.0);
        let mut stream: Vec<f32> = vec![0.0; 1500];
        stream.extend(&marker);
        stream.extend(vec![0.0; 2 * 1024]);
        for (index, block) in stream.chunks(1024).enumerate() {
            let bytes: Vec<u8> = block.iter().flat_map(|s| s.to_le_bytes()).collect();
            let frames = u32::try_from(block.len()).unwrap();
            watch.heard(
                index as u64,
                sample::heard(0, frames, 0),
                Some(bytes.as_slice()),
            );
        }
        let first_frames: Vec<u64> = watch
            .seen
            .iter()
            .filter_map(|seen| match &seen.member {
                AudioMember::Heard(buffer) => Some(buffer.first_frame),
                _ => None,
            })
            .collect();
        assert_eq!(first_frames[..3], [0, 1024, 2048]);

        let listening = watch.listening.take().unwrap();
        drop(listening.samples);
        let found = listening.detector.join().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].first_frame, 1500);
    }

    #[test]
    fn a_buffer_that_was_not_mapped_is_counted_and_fed_as_silence() {
        let mut watch = watch_of(None);
        watch.format_chosen(&stream_members::accepted_formats()[0]);
        watch.heard(1, sample::heard(0, 480, 0), None);
        watch.heard(2, sample::heard(0, 480, 0), None);
        assert_eq!(watch.frames, 960);
        let AudioMember::Heard(second) = &watch.seen[1].member else {
            panic!("a buffer");
        };
        assert_eq!((second.first_frame, second.frames), (480, 480));
    }

    #[test]
    fn a_format_of_another_rate_is_not_listened_to_and_says_why() {
        use spa_pod::bytes::{id, int, object};
        let other_rate = object(
            spa_pod::OBJECT_FORMAT,
            4,
            &[
                (
                    sys::SPA_FORMAT_AUDIO_format,
                    0,
                    id(sys::SPA_AUDIO_FORMAT_F32_LE),
                ),
                (sys::SPA_FORMAT_AUDIO_rate, 0, int(44_100)),
                (sys::SPA_FORMAT_AUDIO_channels, 0, int(2)),
            ],
        );
        let mut watch = watch_of(None);
        watch.format_chosen(&other_rate);
        assert!(watch.listening.is_none());
        assert!(watch.not_listening.as_deref().unwrap().contains("44100 Hz"));
        // The stream that plays never listens.
        let schedule = Schedule {
            lead_frames: 0,
            interval_frames: Schedule::SHORTEST_INTERVAL_FRAMES,
            repeat: 1,
            tail_frames: 0,
        };
        let mut playing = watch_of(Some(Playhead::new(schedule, -40.0)));
        playing.format_chosen(&stream_members::accepted_formats()[0]);
        assert!(playing.listening.is_none() && playing.not_listening.is_none());
    }

    #[test]
    fn frames_are_the_chunk_size_over_the_stride_or_over_one_frame() {
        assert_eq!(frames_in(Some(&sample::block(1024)), 1), 1024);
        let mut no_stride = sample::block(1024);
        no_stride.chunk_stride = 0;
        assert_eq!(frames_in(Some(&no_stride), 1), 1024);
        assert_eq!(frames_in(Some(&no_stride), 2), 512);
        assert_eq!(frames_in(None, 1), 0);
    }

    #[test]
    fn a_chunk_is_read_from_its_offset_and_never_past_its_block() {
        assert_eq!(chunk_range(0, 4096, 32_768), 0..4096);
        assert_eq!(chunk_range(64, 4096, 32_768), 64..4160);
        // An offset past the block wraps into it, and a size past its end
        // is cut at the end.
        assert_eq!(chunk_range(32_768 + 8, 16, 32_768), 8..24);
        assert_eq!(chunk_range(32_000, 4096, 32_768), 32_000..32_768);
        assert_eq!(chunk_range(5, 5, 0), 0..0);
    }

    #[test]
    fn a_buffer_is_filled_to_what_the_graph_asked_for_or_whole() {
        assert_eq!(usize::try_from(STRIDE), Ok(BYTES_PER_SAMPLE));
        assert_eq!(frames_to_write(1024, 8192), 1024);
        assert_eq!(frames_to_write(0, 8192), 8192);
        assert_eq!(frames_to_write(9000, 8192), 8192);
    }

    #[test]
    fn an_ending_state_closes_the_stream_with_what_pipewire_said() {
        let mut watch = watch_of(None);
        watch.state_changed(1, &StreamState::Unconnected, &StreamState::Connecting);
        watch.state_changed(
            2,
            &StreamState::Connecting,
            &StreamState::Error("no target node available".to_owned()),
        );
        assert_eq!(watch.seen.len(), 3);
        assert_eq!(
            watch.seen[2].member,
            AudioMember::Closed {
                how: "stream_error",
                detail: Some("no target node available".to_owned()),
            }
        );
    }
}
