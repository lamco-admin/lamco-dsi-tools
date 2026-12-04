//! The outputs that come and go while a screen cast session lives: What a
//! virtual monitor is to every other client.
//!
//! A session that asks the portal for the source type `virtual` asks the
//! desktop to make a monitor for it. Whether the desktop did is not in the
//! portal's answer: `Start` answers with a stream either way. It is in the
//! Wayland registry, where a new output is a new `wl_output` global, and
//! where the output's end is that global's removal.
//!
//! The watch is a Wayland client of its own, on its own thread, begun before
//! the session is created and ended after it is closed. It lists the outputs
//! that are there when it begins, and then records each `wl_output` global
//! that is announced or removed with the time the event arrived. A new
//! output is bound, so that its name and its mode are in the capture. When
//! the session has been closed, the watch goes on for a short time for the
//! outputs that appeared to be removed, and its last record says which were
//! and which were still there when it stopped looking.
//!
//! It reads `wl_output` only. An output's other descriptions (`xdg-output`,
//! `KWin`'s devices, Mutter's `DisplayConfig`) are what `dsisee output
//! observe --duration` records, run beside the capture and paired with it by
//! the clock both name.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};

use crate::record::{Kind, Native, Phase, Record, Resource};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::wayland;

/// The members of the watch, which the lens reads by name.
pub(crate) const WATCH_MEMBER: &str = "output_watch";
pub(crate) const APPEARED_MEMBER: &str = "output_appeared";
pub(crate) const DESCRIBED_MEMBER: &str = "output_described";
pub(crate) const REMOVED_MEMBER: &str = "output_removed";
pub(crate) const END_MEMBER: &str = "output_watch_end";

const WL_OUTPUT: &str = "wl_output";

/// The highest version of `wl_output` the watch binds, which is the one that
/// has the output's name.
const WL_OUTPUT_VERSION: u32 = 4;

/// How long the watch goes on after the session was closed, for the outputs
/// that appeared during it to be removed.
pub(crate) const REMOVAL_WAIT: Duration = Duration::from_secs(3);

/// How long one look at the display lasts, which is how soon the watch
/// notices that it was told to end.
const LOOK: Duration = Duration::from_millis(50);

/// One output the watch knows of.
struct Known {
    global: u32,
    /// Whether it was there when the watch began.
    at_start: bool,
    removed: bool,
    name: Option<String>,
    description: Option<String>,
    /// The current mode: Width, height, and the refresh rate in millihertz.
    mode: Option<(i32, i32, i32)>,
    scale: Option<i32>,
    /// Held so that the object lives as long as the watch does.
    _proxy: WlOutput,
}

struct Watch {
    mechanism: (&'static str, &'static str),
    records: Vec<Record>,
    known: Vec<Known>,
    /// False until the outputs that were there at the start have been
    /// listed: A global bound before that is one of them.
    began: bool,
}

fn output_resource(global: u32, phase: Phase) -> Resource {
    Resource {
        kind: "output".to_owned(),
        id: u64::from(global),
        phase,
    }
}

impl Watch {
    fn event(&mut self, member: &str, global: u32, phase: Phase, fields: Vec<(String, Native)>) {
        let mut all = vec![("global".to_owned(), Native::U32(global))];
        all.extend(fields);
        let mut record = Record::observed_at(
            self.mechanism,
            member,
            Kind::Event,
            Native::Map(all),
            timing::monotonic_now_ns(),
        );
        record.resource = Some(output_resource(global, phase));
        self.records.push(record);
    }

    fn known_mut(&mut self, global: u32) -> Option<&mut Known> {
        self.known.iter_mut().find(|known| known.global == global)
    }

    /// The outputs that appeared while the watch ran and are still there.
    fn remaining(&self) -> Vec<&Known> {
        self.known
            .iter()
            .filter(|known| !known.at_start && !known.removed)
            .collect()
    }
}

/// What an output is described by, once its `done` has arrived.
fn described_fields(known: &Known) -> Vec<(String, Native)> {
    let mut fields = Vec::new();
    if let Some(name) = &known.name {
        fields.push(("name".to_owned(), Native::Str(name.clone())));
    }
    if let Some(description) = &known.description {
        fields.push(("description".to_owned(), Native::Str(description.clone())));
    }
    if let Some((width, height, refresh)) = known.mode {
        fields.push(("width".to_owned(), Native::I32(width)));
        fields.push(("height".to_owned(), Native::I32(height)));
        // In millihertz, as the protocol sends it.
        fields.push(("refresh".to_owned(), Native::I32(refresh)));
    }
    if let Some(scale) = known.scale {
        fields.push(("scale".to_owned(), Native::I32(scale)));
    }
    fields
}

/// An output as one entry of a list: Its global, and its name when it sent
/// one.
fn listed(known: &Known) -> Native {
    let mut fields = vec![("global".to_owned(), Native::U32(known.global))];
    if let Some(name) = &known.name {
        fields.push(("name".to_owned(), Native::Str(name.clone())));
    }
    Native::Map(fields)
}

impl Dispatch<WlRegistry, GlobalListContents> for Watch {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WL_OUTPUT => {
                if state.known.iter().any(|known| known.global == name) {
                    return;
                }
                let bound = version.min(WL_OUTPUT_VERSION);
                let proxy: WlOutput = registry.bind(name, bound, qh, name);
                state.known.push(Known {
                    global: name,
                    at_start: !state.began,
                    removed: false,
                    name: None,
                    description: None,
                    mode: None,
                    scale: None,
                    _proxy: proxy,
                });
                if state.began {
                    state.event(
                        APPEARED_MEMBER,
                        name,
                        Phase::Created,
                        vec![
                            ("interface".to_owned(), Native::Str(interface)),
                            ("version".to_owned(), Native::U32(version)),
                        ],
                    );
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                let Some(known) = state.known_mut(name).filter(|known| !known.removed) else {
                    return;
                };
                known.removed = true;
                let (at_start, named) = (known.at_start, known.name.clone());
                let mut fields = vec![("was_there_at_start".to_owned(), Native::Bool(at_start))];
                if let Some(name) = named {
                    fields.push(("name".to_owned(), Native::Str(name)));
                }
                state.event(REMOVED_MEMBER, name, Phase::Removed, fields);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for Watch {
    fn event(
        state: &mut Self,
        _proxy: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let began = state.began;
        let Some(known) = state.known_mut(*global) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => known.name = Some(name),
            wl_output::Event::Description { description } => {
                known.description = Some(description);
            }
            wl_output::Event::Scale { factor } => known.scale = Some(factor),
            wl_output::Event::Mode {
                flags,
                width,
                height,
                refresh,
            } => {
                let current = match flags {
                    WEnum::Value(flags) => flags.contains(wl_output::Mode::Current),
                    WEnum::Unknown(raw) => raw & 1 != 0,
                };
                if current {
                    known.mode = Some((width, height, refresh));
                }
            }
            // An output that was there at the start is listed once, when the
            // watch begins. One that appeared is described at each `done`,
            // which is also how a change of its mode reaches the capture.
            wl_output::Event::Done if began && !known.at_start => {
                let fields = described_fields(known);
                state.event(DESCRIBED_MEMBER, *global, Phase::Updated, fields);
            }
            _ => {}
        }
    }
}

/// The record that begins the watch: The outputs that were there before the
/// session was created, or why none could be listed.
fn begun_record(
    mechanism: (&'static str, &'static str),
    outputs: Result<&[Known], &str>,
    arrival_ns: u64,
) -> Record {
    let fields = match outputs {
        Ok(known) => vec![
            ("interface".to_owned(), Native::Str(WL_OUTPUT.to_owned())),
            (
                "outputs".to_owned(),
                Native::List(known.iter().map(listed).collect()),
            ),
        ],
        Err(why) => vec![
            ("interface".to_owned(), Native::Str(WL_OUTPUT.to_owned())),
            ("outputs".to_owned(), Native::not_read(why)),
        ],
    };
    Record::observed_at(
        mechanism,
        WATCH_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// What ends the watch, shared with the thread that runs it.
#[derive(Default)]
struct EndSignal {
    ended: AtomicBool,
    /// Nobody will take the records: The command gave up on its dissector.
    /// The watch then stops at once, so that its thread does not outlive
    /// what it was for.
    abandoned: AtomicBool,
    /// When the session's `Close` was answered, on the instrument's clock,
    /// or zero for a session that was never closed by the instrument.
    session_closed_ns: AtomicU64,
}

/// The record that ends the watch: Which outputs appeared, which of those
/// were removed, and which were still there when the watch stopped looking.
fn ended_record(state: &Watch, session_closed_ns: u64, waited: Duration) -> Record {
    let appeared: Vec<&Known> = state.known.iter().filter(|known| !known.at_start).collect();
    let list = |wanted: &dyn Fn(&Known) -> bool| {
        Native::List(
            appeared
                .iter()
                .filter(|known| wanted(known))
                .map(|known| listed(known))
                .collect(),
        )
    };
    let now_ns = timing::monotonic_now_ns();
    let mut record = Record::observed_at(
        state.mechanism,
        END_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("appeared".to_owned(), list(&|_| true)),
            ("removed".to_owned(), list(&|known| known.removed)),
            ("remaining".to_owned(), list(&|known| !known.removed)),
            (
                "session_closed".to_owned(),
                Native::Bool(session_closed_ns != 0),
            ),
            (
                "waited_after_close_ms".to_owned(),
                Native::U64(waited.as_millis() as u64),
            ),
            (
                "removal_wait_ms".to_owned(),
                Native::U64(REMOVAL_WAIT.as_millis() as u64),
            ),
        ]),
        now_ns,
    );
    if session_closed_ns != 0 {
        record.stamps.insert(
            0,
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: session_closed_ns,
                role: "session_closed".to_owned(),
            },
        );
    }
    record
}

/// Run the watch until it is told to end, and then until the outputs that
/// appeared are gone or [`REMOVAL_WAIT`] is over.
///
/// This blocks on the display socket. It runs on a blocking task.
fn run(mechanism: (&'static str, &'static str), signal: &EndSignal) -> Vec<Record> {
    let mut display = match wayland::connect::<Watch>() {
        Ok(display) => display,
        Err(fault) => {
            return vec![begun_record(
                mechanism,
                Err(&fault.to_string()),
                timing::monotonic_now_ns(),
            )];
        }
    };
    let qh = display.handle();
    let mut state = Watch {
        mechanism,
        records: Vec::new(),
        known: Vec::new(),
        began: false,
    };
    // The registry was read when the connection was made, so the outputs
    // that are there now are bound from its list.
    for global in display.advertised() {
        if global.interface != WL_OUTPUT {
            continue;
        }
        let proxy: WlOutput = display.globals.registry().bind(
            global.name,
            global.version.min(WL_OUTPUT_VERSION),
            &qh,
            global.name,
        );
        state.known.push(Known {
            global: global.name,
            at_start: true,
            removed: false,
            name: None,
            description: None,
            mode: None,
            scale: None,
            _proxy: proxy,
        });
    }
    let listed =
        match display.roundtrip_within(&mut state, "the outputs before the session", || {
            signal.ended.load(Ordering::Relaxed)
        }) {
            Ok(None) => Ok(()),
            Ok(Some(unanswered)) => Err(unanswered.fault().to_string()),
            Err(fault) => Err(fault.to_string()),
        };
    let now_ns = timing::monotonic_now_ns();
    match listed {
        Ok(()) => state
            .records
            .push(begun_record(mechanism, Ok(&state.known), now_ns)),
        Err(why) => {
            state
                .records
                .push(begun_record(mechanism, Err(&why), now_ns));
            return state.records;
        }
    }
    state.began = true;

    let mut stop_at: Option<Instant> = None;
    let mut closed_at: Option<Instant> = None;
    loop {
        if signal.abandoned.load(Ordering::Relaxed) {
            break;
        }
        if signal.ended.load(Ordering::Relaxed) && stop_at.is_none() {
            closed_at = Some(Instant::now());
            stop_at = Some(Instant::now() + REMOVAL_WAIT);
        }
        if let Some(stop_at) = stop_at
            && (state.remaining().is_empty() || Instant::now() >= stop_at)
        {
            break;
        }
        if display.dispatch_once(&mut state, LOOK, &[]).is_err() {
            break;
        }
    }
    let waited = closed_at.map_or(Duration::ZERO, |closed| closed.elapsed());
    let session_closed_ns = signal.session_closed_ns.load(Ordering::Relaxed);
    let ended = ended_record(&state, session_closed_ns, waited);
    state.records.push(ended);
    state.records
}

/// A watch that is running.
pub(crate) struct OutputWatch {
    signal: Arc<EndSignal>,
    running: tokio::task::JoinHandle<Vec<Record>>,
}

/// Begin watching the outputs, under the mechanism of the dissector that
/// opens the session.
pub(crate) fn begin(mechanism: (&'static str, &'static str)) -> OutputWatch {
    let signal = Arc::new(EndSignal::default());
    let running = tokio::task::spawn_blocking({
        let signal = Arc::clone(&signal);
        move || run(mechanism, &signal)
    });
    OutputWatch { signal, running }
}

impl OutputWatch {
    /// End the watch and take its records. `session_closed_ns` is when the
    /// session's `Close` was answered, for a session the instrument closed.
    pub(crate) async fn end(mut self, session_closed_ns: Option<u64>) -> Vec<Record> {
        self.signal
            .session_closed_ns
            .store(session_closed_ns.unwrap_or(0), Ordering::Relaxed);
        self.signal.ended.store(true, Ordering::Relaxed);
        // A watch whose thread did not finish has nothing to hand back, and
        // the session's own records stand without it.
        (&mut self.running).await.unwrap_or_default()
    }
}

impl Drop for OutputWatch {
    fn drop(&mut self) {
        self.signal.abandoned.store(true, Ordering::Relaxed);
    }
}

/// Put the records of a watch among a session's, each before the first of
/// the session's that arrived after it. The session's records keep their
/// order among themselves.
pub(crate) fn merge_by_arrival(session: Vec<Record>, watch: Vec<Record>) -> Vec<Record> {
    let mut merged = Vec::with_capacity(session.len() + watch.len());
    let mut watch = watch.into_iter().peekable();
    for record in session {
        while let Some(seen) =
            watch.next_if(|seen| seen.instrument_arrival_ns < record.instrument_arrival_ns)
        {
            merged.push(seen);
        }
        merged.push(record);
    }
    merged.extend(watch);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    const MECHANISM: (&str, &str) = ("portal-screencast", "capture.portal_screencast");

    fn at(member: &str, arrival_ns: u64) -> Record {
        Record::observed_at(
            MECHANISM,
            member,
            Kind::Event,
            Native::Map(Vec::new()),
            arrival_ns,
        )
    }

    #[test]
    fn a_watchs_records_go_among_the_sessions_by_when_they_arrived() {
        let session = vec![
            at("portal_start", 100),
            at("stream", 100),
            at("buffer", 400),
        ];
        let watch = vec![
            at(WATCH_MEMBER, 10),
            at(APPEARED_MEMBER, 250),
            at(END_MEMBER, 900),
        ];
        let merged = merge_by_arrival(session, watch);
        let members: Vec<&str> = merged.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "output_watch",
                "portal_start",
                "stream",
                "output_appeared",
                "buffer",
                "output_watch_end"
            ]
        );
        // The session's own order is kept where two of its records are not
        // in the order of their stamps.
        let odd = merge_by_arrival(vec![at("b", 300), at("a", 200)], vec![at("w", 250)]);
        let members: Vec<&str> = odd.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(members, ["w", "b", "a"]);
    }

    #[test]
    fn a_watch_that_could_not_list_the_outputs_says_why_in_the_place_of_them() {
        let record = begun_record(MECHANISM, Err("no Wayland display"), 5);
        assert_eq!(record.member, "output_watch");
        assert_eq!(
            record.field("outputs").and_then(Native::why_not_read),
            Some("no Wayland display")
        );
        let listed = begun_record(MECHANISM, Ok(&[]), 5);
        assert_eq!(listed.field("outputs").unwrap().to_text(), "[]");
        assert_eq!(
            listed.field("interface").and_then(Native::as_str),
            Some("wl_output")
        );
    }

    #[test]
    fn the_wait_for_a_removal_is_short_and_stated() {
        assert_eq!(REMOVAL_WAIT, Duration::from_secs(3));
        assert!(LOOK < REMOVAL_WAIT);
    }
}
