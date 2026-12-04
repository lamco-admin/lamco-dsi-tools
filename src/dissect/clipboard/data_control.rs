//! The two data-control protocols: `ext-data-control-v1` and
//! `wlr-data-control-unstable-v1`.
//!
//! Both hand a client the seat's selections without the client having a
//! window in focus, which is what a clipboard manager or a remote desktop
//! server needs and what the core `wl_data_device` does not give. The second
//! is the wlroots protocol the first was made from, and their requests and
//! events are the same in everything this instrument uses, so one client is
//! written once and built for each: Every record carries the mechanism of
//! the protocol it came through, and nothing of one is passed off as the
//! other.
//!
//! Watching: The client binds the manager, asks for a device for every seat,
//! and records what the compositor sends: Each offer, each mime type the
//! offer names, which offer is the selection and which the primary
//! selection, and those changing. A selection's content is read only when
//! the command asked for it, as one mime type, through a pipe. What is
//! recorded of the content is its length, its SHA-256 and when it arrived.
//!
//! Setting, which only `dsido` does: The client creates a source that offers
//! content it holds, makes it the selection, and records each time the
//! compositor asks for the content on behalf of a client that pastes, with
//! when it asked and when the content had been written.
//!
//! The part that makes records is pure and is what the tests cover.

use std::collections::HashMap;
use std::time::Duration;

use super::content::{self, ContentLimits, ContentSeen};
use crate::record::{Correlation, Initiative, Kind, Native, Phase, Record, ResKind, Resource};
use crate::timing::{ClockSource, Stamp};

/// One of the two protocols, as the instrument names it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Protocol {
    /// The watching dissector's mechanism.
    pub watch: (&'static str, &'static str),
    /// The setting driver's mechanism.
    pub set: (&'static str, &'static str),
    /// The manager global that makes the protocol present.
    pub manager: &'static str,
    pub name: &'static str,
}

pub(crate) const EXT: Protocol = Protocol {
    watch: ("ext-data-control", "clipboard.ext_data_control"),
    set: ("set-ext-data-control", "clipboard.set_ext_data_control"),
    manager: "ext_data_control_manager_v1",
    name: "ext-data-control-v1",
};

pub(crate) const WLR: Protocol = Protocol {
    watch: ("wlr-data-control", "clipboard.wlr_data_control"),
    set: ("set-wlr-data-control", "clipboard.set_wlr_data_control"),
    manager: "zwlr_data_control_manager_v1",
    name: "wlr-data-control-unstable-v1",
};

/// Which of a seat's two selections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Which {
    /// The clipboard: What copy and paste use.
    Selection,
    /// The primary selection: What a middle click pastes.
    Primary,
}

impl Which {
    /// The name of the protocol's event for it.
    pub(crate) fn member(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::Primary => "primary_selection",
        }
    }
}

/// What a watch is asked to do.
#[derive(Debug, Clone)]
pub(crate) struct WatchPlan {
    /// How long to go on recording after the selections were first read.
    /// Zero reads the present state and returns.
    pub duration: Duration,
    /// Read the content of each selection that is seen.
    pub read: bool,
    /// The mime types to read a selection as, in order of preference.
    /// Empty means the text types.
    pub mime_types: Vec<String>,
    pub limits: ContentLimits,
}

/// What a set is asked to do.
#[derive(Debug, Clone)]
pub(crate) struct SetPlan {
    pub which: Which,
    pub content: Vec<u8>,
    pub mime_types: Vec<String>,
    /// How long the selection is held. A selection lives as long as the
    /// client that owns it.
    pub hold: Duration,
    /// How much of the content goes into the capture. Zero keeps none.
    pub keep_bytes: usize,
}

fn instrument(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

/// The member of an offer or selection event that says it belongs to the
/// state the client found when it bound, and is no change it watched. The
/// lens that pairs a set with a watch reads it by this name.
const INITIAL_FIELD: &str = "initial";

/// The records of one client, and what it has learned about the offers.
///
/// The client in front of a protocol turns each event into a call here, so
/// that what an event becomes as a record is decided in one place for both.
#[derive(Debug)]
pub(crate) struct Recorder {
    mechanism: (&'static str, &'static str),
    pub records: Vec<Record>,
    /// The mime types each live offer has named.
    offers: HashMap<u64, Vec<String>>,
    /// The offer each selection of each seat points at.
    current: HashMap<(u32, Which), u64>,
    reads: u64,
    /// Whether the client is still taking in the state it found: From its
    /// first request until the round trips that follow its binding have been
    /// answered. An offer or a selection that arrives in that time was
    /// already there, and is marked `initial`.
    taking_initial_state: bool,
}

/// A read the client should now start: The offer and the mime type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadWanted {
    pub read: u64,
    pub which: Which,
    pub offer: u64,
    pub mime_type: String,
}

impl Recorder {
    pub(crate) fn new(mechanism: (&'static str, &'static str)) -> Self {
        Self {
            mechanism,
            records: Vec::new(),
            offers: HashMap::new(),
            current: HashMap::new(),
            reads: 0,
            taking_initial_state: true,
        }
    }

    /// The state the client found has been taken in: What arrives from now
    /// on is a change it watched happen.
    pub(crate) fn initial_state_taken(&mut self) {
        self.taking_initial_state = false;
    }

    /// The fields of an offer or selection event, with the mark of one that
    /// belongs to the state the client found. An event the client watched
    /// happen has no such member.
    fn found_or_watched(&self, mut fields: Vec<(String, Native)>) -> Vec<(String, Native)> {
        if self.taking_initial_state {
            fields.push((INITIAL_FIELD.to_owned(), Native::Bool(true)));
        }
        fields
    }

    fn event(
        &mut self,
        member: &str,
        fields: Vec<(String, Native)>,
        arrival_ns: u64,
    ) -> &mut Record {
        self.records.push(Record::observed_at(
            self.mechanism,
            member,
            Kind::Event,
            Native::Map(fields),
            arrival_ns,
        ));
        let last = self.records.len() - 1;
        &mut self.records[last]
    }

    /// Something the instrument asked for, stamped when it asked.
    fn op(
        &mut self,
        member: &str,
        fields: Vec<(String, Native)>,
        requested_ns: u64,
    ) -> &mut Record {
        let mut record = Record::observed_at(
            self.mechanism,
            member,
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(fields),
            requested_ns,
        );
        "requested".clone_into(&mut record.stamps[0].role);
        self.records.push(record);
        let last = self.records.len() - 1;
        &mut self.records[last]
    }

    /// A round trip of the setup that the compositor did not answer.
    pub(crate) fn round_trip_unanswered(
        &mut self,
        unanswered: &crate::transport::wayland::round_trip::Unanswered,
        arrival_ns: u64,
    ) {
        self.records
            .push(unanswered.record(self.mechanism, arrival_ns));
    }

    pub(crate) fn global_bound(&mut self, interface: &str, version: u32, arrival_ns: u64) {
        self.records.push(Record::observed_at(
            self.mechanism,
            "global_bound",
            Kind::Snapshot,
            Native::Map(vec![
                ("interface".to_owned(), Native::Str(interface.to_owned())),
                ("version".to_owned(), Native::U32(version)),
            ]),
            arrival_ns,
        ));
    }

    pub(crate) fn seat_name(&mut self, seat_global: u32, name: &str, arrival_ns: u64) {
        self.event(
            "seat_name",
            vec![
                ("seat_global".to_owned(), Native::U32(seat_global)),
                ("name".to_owned(), Native::Str(name.to_owned())),
            ],
            arrival_ns,
        );
    }

    /// The instrument asking for a seat's device, which is what makes the
    /// compositor send that seat's selections.
    pub(crate) fn device_requested(&mut self, seat_global: u32, requested_ns: u64) {
        self.op(
            "get_data_device",
            vec![("seat_global".to_owned(), Native::U32(seat_global))],
            requested_ns,
        );
    }

    /// `data_offer`: The compositor introduces an offer.
    pub(crate) fn offer_introduced(&mut self, offer: u64, arrival_ns: u64) {
        self.offers.insert(offer, Vec::new());
        let fields = self.found_or_watched(vec![("offer".to_owned(), Native::U64(offer))]);
        let record = self.event("data_offer", fields, arrival_ns);
        record.resource = Some(Resource {
            kind: "offer".to_owned(),
            id: offer,
            phase: Phase::Created,
        });
    }

    /// `offer`: The offer names one mime type it can be read as.
    pub(crate) fn mime_offered(&mut self, offer: u64, mime_type: &str, arrival_ns: u64) {
        self.offers
            .entry(offer)
            .or_default()
            .push(mime_type.to_owned());
        let fields = self.found_or_watched(vec![
            ("offer".to_owned(), Native::U64(offer)),
            ("mime_type".to_owned(), Native::Str(mime_type.to_owned())),
        ]);
        let record = self.event("offer", fields, arrival_ns);
        record.correlation = Some(Correlation::Id(offer));
    }

    /// `selection` or `primary_selection`: The seat's selection is now this
    /// offer, or nothing. The offer the selection pointed at before comes
    /// back, for the client to destroy as the protocol requires.
    pub(crate) fn selection(
        &mut self,
        which: Which,
        seat_global: u32,
        offer: Option<u64>,
        arrival_ns: u64,
    ) -> Option<u64> {
        let fields = self.found_or_watched(vec![
            ("seat_global".to_owned(), Native::U32(seat_global)),
            ("offer".to_owned(), offer.map_or(Native::Null, Native::U64)),
        ]);
        let record = self.event(which.member(), fields, arrival_ns);
        record.correlation = offer.map(Correlation::Id);
        let before = match offer {
            Some(offer) => self.current.insert((seat_global, which), offer),
            None => self.current.remove(&(seat_global, which)),
        };
        before.filter(|old| Some(*old) != offer)
    }

    /// The read to start for a selection that was just seen, when content is
    /// being read: The offer and the mime type chosen. A selection none of
    /// whose types is wanted is recorded as not read, with what it offers,
    /// and nothing comes back.
    pub(crate) fn read_wanted(
        &mut self,
        which: Which,
        offer: u64,
        wanted: &[String],
        now_ns: u64,
    ) -> Option<ReadWanted> {
        let offered = self.offers.get(&offer).cloned().unwrap_or_default();
        let Some(mime_type) = content::mime_to_read(&offered, wanted) else {
            self.records.push(Record::observed_at(
                self.mechanism,
                "content_not_read",
                Kind::Snapshot,
                Native::Map(vec![
                    ("offer".to_owned(), Native::U64(offer)),
                    (
                        "selection".to_owned(),
                        Native::Str(which.member().to_owned()),
                    ),
                    (
                        "reason".to_owned(),
                        Native::Str(
                            if wanted.is_empty() {
                                "the offer names no text mime type"
                            } else {
                                "the offer names none of the mime types asked for"
                            }
                            .to_owned(),
                        ),
                    ),
                    (
                        "offered".to_owned(),
                        Native::List(offered.into_iter().map(Native::Str).collect()),
                    ),
                ]),
                now_ns,
            ));
            return None;
        };
        let read = self.reads;
        self.reads += 1;
        Some(ReadWanted {
            read,
            which,
            offer,
            mime_type: mime_type.to_owned(),
        })
    }

    /// The instrument's `receive` request for a read.
    pub(crate) fn receive_requested(&mut self, wanted: &ReadWanted, requested_ns: u64) {
        let record = self.op(
            "receive",
            vec![
                ("read".to_owned(), Native::U64(wanted.read)),
                ("offer".to_owned(), Native::U64(wanted.offer)),
                (
                    "selection".to_owned(),
                    Native::Str(wanted.which.member().to_owned()),
                ),
                (
                    "mime_type".to_owned(),
                    Native::Str(wanted.mime_type.clone()),
                ),
            ],
            requested_ns,
        );
        record.correlation = Some(Correlation::Positional(wanted.read));
    }

    /// What a read saw: The content's length and fingerprint, with when it
    /// was asked for, when its first byte arrived and when it ended.
    pub(crate) fn received(&mut self, wanted: &ReadWanted, requested_ns: u64, seen: &ContentSeen) {
        let mut fields = vec![
            ("read".to_owned(), Native::U64(wanted.read)),
            ("offer".to_owned(), Native::U64(wanted.offer)),
            (
                "selection".to_owned(),
                Native::Str(wanted.which.member().to_owned()),
            ),
            (
                "mime_type".to_owned(),
                Native::Str(wanted.mime_type.clone()),
            ),
        ];
        fields.extend(content::content_fields(seen));
        let record = self.event("received", fields, seen.end_ns);
        record.correlation = Some(Correlation::Positional(wanted.read));
        let mut stamps = vec![instrument("requested", requested_ns)];
        stamps.extend(seen.first_byte_ns.map(|at| instrument("first_byte", at)));
        stamps.push(instrument("ended", seen.end_ns));
        record.stamps = stamps;
    }

    /// `finished`: The device is no longer valid, as when its seat is gone.
    pub(crate) fn finished(&mut self, seat_global: u32, arrival_ns: u64) {
        self.event(
            "finished",
            vec![("seat_global".to_owned(), Native::U32(seat_global))],
            arrival_ns,
        );
    }

    /// An offer the client destroyed because a newer one replaced it.
    pub(crate) fn offer_gone(&mut self, offer: u64) {
        self.offers.remove(&offer);
    }

    /// The mime types the offer of a seat's selection names, for a caller
    /// that says what was there before it changed it.
    pub(crate) fn offered_now(&self, seat_global: u32, which: Which) -> Option<&[String]> {
        let offer = self.current.get(&(seat_global, which))?;
        self.offers.get(offer).map(Vec::as_slice)
    }

    // ── Setting ─────────────────────────────────────────────────────────────

    /// What `dsido` was asked to put on the clipboard, before it does.
    pub(crate) fn set_asked(&mut self, plan: &SetPlan, seat_global: u32, requested_ns: u64) {
        let before = self
            .offered_now(seat_global, plan.which)
            .map(|types| types.iter().cloned().map(Native::Str).collect());
        let mut fields = vec![
            ("action".to_owned(), Native::Str("set_selection".to_owned())),
            (
                "selection".to_owned(),
                Native::Str(plan.which.member().to_owned()),
            ),
            ("seat_global".to_owned(), Native::U32(seat_global)),
            (
                "mime_types".to_owned(),
                Native::List(plan.mime_types.iter().cloned().map(Native::Str).collect()),
            ),
        ];
        fields.extend(content::own_content_fields(&plan.content, plan.keep_bytes));
        fields.push((
            "hold_ms".to_owned(),
            Native::U64(plan.hold.as_millis() as u64),
        ));
        // What the selection offered before, which this command replaces and
        // does not put back: Another client owned it.
        fields.push((
            "replaces_mime_types".to_owned(),
            before.map_or(Native::Null, Native::List),
        ));
        self.op("action", fields, requested_ns);
    }

    /// The source made the selection: Asked at `requested_ns`, and written
    /// to the display at `sent_ns`.
    pub(crate) fn selection_set(
        &mut self,
        which: Which,
        seat_global: u32,
        requested_ns: u64,
        sent_ns: u64,
    ) {
        let member = match which {
            Which::Selection => "set_selection",
            Which::Primary => "set_primary_selection",
        };
        let record = self.op(
            member,
            vec![("seat_global".to_owned(), Native::U32(seat_global))],
            requested_ns,
        );
        record.stamps.push(instrument("sent", sent_ns));
        record.instrument_arrival_ns = sent_ns;
    }

    /// `send`: The compositor asks the source for the content as one mime
    /// type, for a client that reads the selection. `written` is what the
    /// instrument then wrote, or why it could not.
    pub(crate) fn send_asked(
        &mut self,
        mime_type: &str,
        arrival_ns: u64,
        written: &Result<u64, String>,
        written_ns: u64,
    ) {
        let mut fields = vec![
            ("mime_type".to_owned(), Native::Str(mime_type.to_owned())),
            (
                "fd".to_owned(),
                Native::OpaqueRes {
                    kind: ResKind::Consumable,
                    meta: Vec::new(),
                },
            ),
        ];
        match written {
            Ok(bytes) => fields.push(("bytes_written".to_owned(), Native::U64(*bytes))),
            Err(why) => fields.push(("bytes_written".to_owned(), Native::not_read(why.clone()))),
        }
        let record = self.event("send", fields, arrival_ns);
        record.stamps.push(instrument("written", written_ns));
    }

    /// `cancelled`: The source is no longer the selection, as when another
    /// client copied something.
    pub(crate) fn cancelled(&mut self, arrival_ns: u64) {
        self.event("cancelled", Vec::new(), arrival_ns);
    }

    /// The instrument giving the selection up, which destroying its source
    /// does, and why it did.
    pub(crate) fn released(&mut self, how: &str, sends: u64, requested_ns: u64) {
        self.op(
            "selection_released",
            vec![
                ("how".to_owned(), Native::Str(how.to_owned())),
                ("sends".to_owned(), Native::U64(sends)),
            ],
            requested_ns,
        );
    }
}

/// The client of one data-control protocol. `$root` is the module that holds
/// the protocol's four interfaces, each named by its module and its type.
macro_rules! data_control_client {
    (
        $name:ident, $protocol:expr, $versions:expr, $primary_since:expr,
        [$($root:ident)::+],
        $manager_mod:ident :: $Manager:ident,
        $device_mod:ident :: $Device:ident,
        $offer_mod:ident :: $Offer:ident,
        $source_mod:ident :: $Source:ident
    ) => {
        pub(crate) mod $name {
            use std::io::Write;
            use std::os::fd::{AsFd, OwnedFd};
            use std::time::{Duration, Instant};

            use wayland_client::globals::GlobalListContents;
            use wayland_client::protocol::wl_registry::WlRegistry;
            use wayland_client::protocol::wl_seat::{self, WlSeat};
            use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
            use $($root)::+::$device_mod::{self, $Device};
            use $($root)::+::$manager_mod::$Manager;
            use $($root)::+::$offer_mod::{self, $Offer};
            use $($root)::+::$source_mod::{self, $Source};

            use super::{Protocol, ReadWanted, Recorder, SetPlan, WatchPlan, Which};
            use crate::cli::RequestedWindow;
            use crate::dissect::clipboard::content::{ContentRead, Ended};
            use crate::dissector::FellShort;
            use crate::record::Record;
            use crate::timing::monotonic_now_ns;
            use crate::transport::{Fault, wayland};

            pub(crate) const PROTOCOL: &Protocol = &$protocol;

            /// The longest the client waits between looks at its deadlines.
            const TICK: Duration = Duration::from_millis(100);

            /// A read that is going on: The pipe, and what came through it.
            struct Reading {
                wanted: ReadWanted,
                pipe: std::io::PipeReader,
                content: ContentRead,
                requested_ns: u64,
                give_up: Instant,
            }

            /// One time the content was asked for: What it was asked as, when,
            /// and where the thread that writes it reports.
            struct Sending {
                mime_type: String,
                arrival_ns: u64,
                written: std::sync::mpsc::Receiver<(Result<u64, String>, u64)>,
            }

            /// The content a set offers, and how often it was asked for.
            struct Offering {
                content: std::sync::Arc<Vec<u8>>,
                sends: u64,
                cancelled: bool,
                /// Writes that have not reported yet. A reader takes the
                /// content when it gets to it, and the display's events are
                /// not held up for that.
                sending: Vec<Sending>,
            }

            struct Client {
                recorder: Recorder,
                offers: Vec<$Offer>,
                /// Selections seen that are to be read: The seat is not
                /// needed once the offer is known.
                seen: Vec<(Which, u64)>,
                /// Offers a newer selection replaced.
                replaced: Vec<u64>,
                offering: Option<Offering>,
                finished: bool,
            }

            impl Dispatch<WlRegistry, GlobalListContents> for Client {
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

            impl Dispatch<WlSeat, u32> for Client {
                fn event(
                    state: &mut Self,
                    _proxy: &WlSeat,
                    event: wl_seat::Event,
                    seat_global: &u32,
                    _conn: &Connection,
                    _qh: &QueueHandle<Self>,
                ) {
                    if let wl_seat::Event::Name { name } = event {
                        state
                            .recorder
                            .seat_name(*seat_global, &name, monotonic_now_ns());
                    }
                }
            }

            wayland_client::delegate_noop!(Client: ignore $Manager);

            impl Dispatch<$Device, u32> for Client {
                fn event(
                    state: &mut Self,
                    _proxy: &$Device,
                    event: $device_mod::Event,
                    seat_global: &u32,
                    _conn: &Connection,
                    _qh: &QueueHandle<Self>,
                ) {
                    let arrival_ns = monotonic_now_ns();
                    let id_of = |offer: &$Offer| u64::from(offer.id().protocol_id());
                    match event {
                        $device_mod::Event::DataOffer { id } => {
                            state.recorder.offer_introduced(id_of(&id), arrival_ns);
                            state.offers.push(id);
                        }
                        $device_mod::Event::Selection { id } => {
                            state.selected(Which::Selection, *seat_global, id.as_ref().map(id_of), arrival_ns);
                        }
                        $device_mod::Event::PrimarySelection { id } => {
                            state.selected(Which::Primary, *seat_global, id.as_ref().map(id_of), arrival_ns);
                        }
                        $device_mod::Event::Finished => {
                            state.finished = true;
                            state.recorder.finished(*seat_global, arrival_ns);
                        }
                        _ => {}
                    }
                }

                wayland_client::event_created_child!(Client, $Device, [
                    $device_mod::EVT_DATA_OFFER_OPCODE => ($Offer, ()),
                ]);
            }

            impl Dispatch<$Offer, ()> for Client {
                fn event(
                    state: &mut Self,
                    proxy: &$Offer,
                    event: $offer_mod::Event,
                    _data: &(),
                    _conn: &Connection,
                    _qh: &QueueHandle<Self>,
                ) {
                    if let $offer_mod::Event::Offer { mime_type } = event {
                        state.recorder.mime_offered(
                            u64::from(proxy.id().protocol_id()),
                            &mime_type,
                            monotonic_now_ns(),
                        );
                    }
                }
            }

            impl Dispatch<$Source, ()> for Client {
                fn event(
                    state: &mut Self,
                    _proxy: &$Source,
                    event: $source_mod::Event,
                    _data: &(),
                    _conn: &Connection,
                    _qh: &QueueHandle<Self>,
                ) {
                    let arrival_ns = monotonic_now_ns();
                    match event {
                        $source_mod::Event::Send { mime_type, fd } => {
                            let Some(offering) = state.offering.as_mut() else {
                                return;
                            };
                            offering.sends += 1;
                            let (report, written) = std::sync::mpsc::channel();
                            let content = std::sync::Arc::clone(&offering.content);
                            std::thread::spawn(move || {
                                let result = write_content(fd, &content);
                                // The command may be gone by now, and then
                                // nobody reads the report.
                                let _ = report.send((result, monotonic_now_ns()));
                            });
                            offering.sending.push(Sending {
                                mime_type,
                                arrival_ns,
                                written,
                            });
                        }
                        $source_mod::Event::Cancelled => {
                            if let Some(offering) = state.offering.as_mut() {
                                offering.cancelled = true;
                            }
                            state.recorder.cancelled(arrival_ns);
                        }
                        _ => {}
                    }
                }
            }

            /// Write the content into the pipe the compositor handed over and
            /// close it, which is what tells the reader the content is whole.
            fn write_content(fd: OwnedFd, content: &[u8]) -> Result<u64, String> {
                let mut pipe = std::fs::File::from(fd);
                pipe.write_all(content)
                    .and_then(|()| pipe.flush())
                    .map(|()| content.len() as u64)
                    .map_err(|error| error.to_string())
            }

            impl Client {
                /// Record the writes that have reported since the last look.
                /// With `give_up`, one that has not reported is recorded as
                /// not written, since the selection is being given up.
                fn record_sends(&mut self, give_up: bool) {
                    let Some(offering) = self.offering.as_mut() else {
                        return;
                    };
                    let mut waiting = Vec::new();
                    for sending in std::mem::take(&mut offering.sending) {
                        let reported = if give_up {
                            sending
                                .written
                                .recv_timeout(Duration::from_millis(200))
                                .ok()
                        } else {
                            sending.written.try_recv().ok()
                        };
                        match reported {
                            Some((written, written_ns)) => self.recorder.send_asked(
                                &sending.mime_type,
                                sending.arrival_ns,
                                &written,
                                written_ns,
                            ),
                            None if give_up => self.recorder.send_asked(
                                &sending.mime_type,
                                sending.arrival_ns,
                                &Err("the reader had not taken the content when the selection \
                                      was given up"
                                    .to_owned()),
                                monotonic_now_ns(),
                            ),
                            None => waiting.push(sending),
                        }
                    }
                    offering.sending = waiting;
                }

                fn selected(&mut self, which: Which, seat_global: u32, offer: Option<u64>, arrival_ns: u64) {
                    let replaced = self.recorder.selection(which, seat_global, offer, arrival_ns);
                    self.replaced.extend(replaced);
                    self.seen.extend(offer.map(|offer| (which, offer)));
                }

                fn proxy_of(&self, offer: u64) -> Option<&$Offer> {
                    self.offers
                        .iter()
                        .find(|proxy| u64::from(proxy.id().protocol_id()) == offer)
                }

                /// Destroy the offers a newer selection replaced, except one a
                /// read is still coming through.
                fn drop_replaced(&mut self, readings: &[Reading]) {
                    let busy = |offer: u64| readings.iter().any(|r| r.wanted.offer == offer);
                    let (keep, gone): (Vec<u64>, Vec<u64>) =
                        self.replaced.iter().partition(|offer| busy(**offer));
                    self.replaced = keep;
                    for offer in gone {
                        if let Some(proxy) = self.proxy_of(offer) {
                            proxy.destroy();
                        }
                        self.offers
                            .retain(|proxy| u64::from(proxy.id().protocol_id()) != offer);
                        self.recorder.offer_gone(offer);
                    }
                }
            }

            /// The bound manager, the seats and a device for each.
            struct Bound {
                display: wayland::Session<Client>,
                manager: $Manager,
                devices: Vec<(u32, $Device)>,
                _seats: Vec<WlSeat>,
            }

            /// Connect, bind the manager, and ask for every seat's device.
            /// Two round trips later the client has each seat's selections.
            fn bind(state: &mut Client, window: &RequestedWindow) -> Result<Bound, Fault> {
                let mut display = wayland::connect::<Client>()?;
                let qh = display.handle();
                let manager: $Manager = display.bind($versions, ())?;
                state.recorder.global_bound(
                    PROTOCOL.manager,
                    manager.version(),
                    monotonic_now_ns(),
                );
                let mut seats = Vec::new();
                let mut devices = Vec::new();
                for global in display.advertised() {
                    if global.interface != "wl_seat" {
                        continue;
                    }
                    let seat: WlSeat = display.globals.registry().bind(
                        global.name,
                        global.version.min(2),
                        &qh,
                        global.name,
                    );
                    state
                        .recorder
                        .device_requested(global.name, monotonic_now_ns());
                    devices.push((global.name, manager.get_data_device(&seat, &qh, global.name)));
                    seats.push(seat);
                }
                if devices.is_empty() {
                    return Err(Fault::not_available(
                        "the compositor advertises no wl_seat, and a selection belongs to a seat",
                    ));
                }
                // The first brings the offers and the selections; the second
                // the mime types of offers that were introduced last.
                for purpose in [
                    "the offers and the selections",
                    "the mime types of the offers introduced last",
                ] {
                    let unanswered =
                        display.roundtrip_within(state, purpose, || window.is_cut())?;
                    if let Some(unanswered) = unanswered {
                        state
                            .recorder
                            .round_trip_unanswered(&unanswered, monotonic_now_ns());
                        return Err(unanswered.fault());
                    }
                }
                // Everything until here was there before the client looked.
                state.recorder.initial_state_taken();
                Ok(Bound {
                    display,
                    manager,
                    devices,
                    _seats: seats,
                })
            }

            /// Start the reads for the selections seen since the last look.
            fn start_reads(
                state: &mut Client,
                display: &wayland::Session<Client>,
                plan: &WatchPlan,
                readings: &mut Vec<Reading>,
            ) {
                for (which, offer) in std::mem::take(&mut state.seen) {
                    if !plan.read {
                        continue;
                    }
                    let now_ns = monotonic_now_ns();
                    let Some(wanted) =
                        state
                            .recorder
                            .read_wanted(which, offer, &plan.mime_types, now_ns)
                    else {
                        continue;
                    };
                    let Some(proxy) = state.proxy_of(offer) else {
                        continue;
                    };
                    let Ok((reader, writer)) = std::io::pipe() else {
                        continue;
                    };
                    let requested_ns = monotonic_now_ns();
                    proxy.receive(wanted.mime_type.clone(), writer.as_fd());
                    // The request carries the pipe's writing end. Once it is
                    // written the instrument closes its own copy, so that the
                    // source closing its end is the end of the data.
                    let _ = display.conn.flush();
                    drop(writer);
                    state.recorder.receive_requested(&wanted, requested_ns);
                    readings.push(Reading {
                        wanted,
                        pipe: reader,
                        content: ContentRead::begin(plan.limits),
                        requested_ns,
                        give_up: Instant::now() + plan.limits.read_timeout,
                    });
                }
            }

            /// Read what is ready on each pipe, and end the reads that are
            /// over: The data ended, the limit was reached, or time ran out.
            fn advance_reads(state: &mut Client, readings: &mut Vec<Reading>, readable: &[bool]) {
                let mut buffer = vec![0u8; 64 * 1024];
                let mut going = Vec::with_capacity(readings.len());
                for (index, mut reading) in std::mem::take(readings).into_iter().enumerate() {
                    let mut ended = None;
                    if readable.get(index).copied().unwrap_or(false) {
                        match rustix::io::read(&reading.pipe, &mut buffer[..]) {
                            Ok(0) => ended = Some(Ended::EndOfData),
                            Ok(count) => {
                                if !reading.content.feed(&buffer[..count], monotonic_now_ns()) {
                                    ended = Some(Ended::LimitReached);
                                }
                            }
                            Err(error) => ended = Some(Ended::Failed(error.to_string())),
                        }
                    }
                    if ended.is_none() && Instant::now() >= reading.give_up {
                        ended = Some(Ended::TimedOut);
                    }
                    match ended {
                        Some(ended) => finish_read(state, reading, ended),
                        None => going.push(reading),
                    }
                }
                *readings = going;
            }

            fn finish_read(state: &mut Client, reading: Reading, ended: Ended) {
                let seen = reading.content.finish(ended, monotonic_now_ns());
                state
                    .recorder
                    .received(&reading.wanted, reading.requested_ns, &seen);
            }

            fn new_client(mechanism: (&'static str, &'static str)) -> Client {
                Client {
                    recorder: Recorder::new(mechanism),
                    offers: Vec::new(),
                    seen: Vec::new(),
                    replaced: Vec::new(),
                    offering: None,
                    finished: false,
                }
            }

            /// Record the selections, and their changes for as long as the
            /// plan says, reading content when it asks for that.
            ///
            /// This blocks on the display socket. Call it from a blocking
            /// task.
            pub(crate) fn watch(
                plan: &WatchPlan,
                window: &RequestedWindow,
            ) -> Result<Vec<Record>, FellShort> {
                let mut state = new_client(PROTOCOL.watch);
                let mut bound = match bind(&mut state, window) {
                    Ok(bound) => bound,
                    Err(fault) => return Err(FellShort::after(state.recorder.records, fault)),
                };
                let mut readings: Vec<Reading> = Vec::new();
                let open = window.open(plan.duration);
                let deadline = Instant::now() + plan.duration;
                loop {
                    start_reads(&mut state, &bound.display, plan, &mut readings);
                    state.drop_replaced(&readings);
                    let over = Instant::now() >= deadline || window.is_cut() || state.finished;
                    // A read that is under way when the window ends is given
                    // its own time to finish, and no new one is started.
                    if over && (readings.is_empty() || window.is_cut()) {
                        break;
                    }
                    let fds: Vec<_> = readings.iter().map(|r| r.pipe.as_fd()).collect();
                    let readable = match bound.display.dispatch_once(&mut state, TICK, &fds) {
                        Ok(readable) => readable,
                        Err(fault) => return Err(FellShort::after(state.recorder.records, fault)),
                    };
                    drop(fds);
                    advance_reads(&mut state, &mut readings, &readable);
                }
                drop(open);
                for reading in readings {
                    finish_read(&mut state, reading, Ended::WindowClosed);
                }
                for (_, device) in &bound.devices {
                    device.destroy();
                }
                let _ = bound.display.conn.flush();
                Ok(state.recorder.records)
            }

            /// Make the plan's content the selection of the first seat, hold
            /// it, and record each time it is asked for.
            ///
            /// This blocks on the display socket. Call it from a blocking
            /// task.
            pub(crate) fn set(
                plan: &SetPlan,
                window: &RequestedWindow,
            ) -> Result<Vec<Record>, FellShort> {
                let mut state = new_client(PROTOCOL.set);
                let mut bound = match bind(&mut state, window) {
                    Ok(bound) => bound,
                    Err(fault) => return Err(FellShort::after(state.recorder.records, fault)),
                };
                let fell_short =
                    |state: Client, fault: Fault| FellShort::after(state.recorder.records, fault);
                if plan.which == Which::Primary && bound.manager.version() < $primary_since {
                    return Err(fell_short(
                        state,
                        Fault::not_available(format!(
                            "the compositor offers {} at version {}, and the primary selection \
                             needs version {}",
                            PROTOCOL.manager,
                            bound.manager.version(),
                            $primary_since
                        )),
                    ));
                }
                let (seat_global, device) = &bound.devices[0];
                let qh = bound.display.handle();
                state
                    .recorder
                    .set_asked(plan, *seat_global, monotonic_now_ns());
                state.offering = Some(Offering {
                    content: std::sync::Arc::new(plan.content.clone()),
                    sends: 0,
                    cancelled: false,
                    sending: Vec::new(),
                });
                let source = bound.manager.create_data_source(&qh, ());
                for mime_type in &plan.mime_types {
                    source.offer(mime_type.clone());
                }
                let requested_ns = monotonic_now_ns();
                match plan.which {
                    Which::Selection => device.set_selection(Some(&source)),
                    Which::Primary => device.set_primary_selection(Some(&source)),
                }
                if let Err(error) = bound.display.conn.flush() {
                    let fault = Fault::failed(format!("writing to the Wayland display: {error}"));
                    return Err(fell_short(state, fault));
                }
                state.recorder.selection_set(
                    plan.which,
                    *seat_global,
                    requested_ns,
                    monotonic_now_ns(),
                );

                let open = window.open(plan.hold);
                let deadline = Instant::now() + plan.hold;
                let cancelled =
                    |state: &Client| state.offering.as_ref().is_some_and(|o| o.cancelled);
                while Instant::now() < deadline && !window.is_cut() && !cancelled(&state) {
                    if let Err(fault) = bound.display.dispatch_once(&mut state, TICK, &[]) {
                        return Err(fell_short(state, fault));
                    }
                    state.record_sends(false);
                    state.seen.clear();
                    state.drop_replaced(&[]);
                }
                drop(open);
                state.record_sends(true);
                let how = if cancelled(&state) {
                    "cancelled"
                } else if window.is_cut() {
                    "cut_short"
                } else {
                    "hold_elapsed"
                };
                let sends = state.offering.as_ref().map_or(0, |o| o.sends);
                state.recorder.released(how, sends, monotonic_now_ns());
                // Destroying the source is what gives the selection up.
                source.destroy();
                let _ = bound.display.conn.flush();
                Ok(state.recorder.records)
            }
        }
    };
}

data_control_client!(
    ext,
    super::EXT,
    1..=1,
    1,
    [wayland_protocols::ext::data_control::v1::client],
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::ExtDataControlSourceV1
);

data_control_client!(
    wlr,
    super::WLR,
    1..=2,
    2,
    [wayland_protocols_wlr::data_control::v1::client],
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissect::clipboard::content::{ContentRead, Ended};

    fn recorder() -> Recorder {
        Recorder::new(EXT.watch)
    }

    #[test]
    fn a_round_trip_nobody_answered_is_recorded_in_the_mechanism_of_its_protocol() {
        use crate::transport::wayland::round_trip::{EndedBy, Unanswered};

        let unanswered = Unanswered {
            purpose: "the offers and the selections",
            ended_by: EndedBy::OutOfTime,
            wait: Duration::from_secs(10),
        };
        for mechanism in [EXT.watch, EXT.set, WLR.watch, WLR.set] {
            let mut recorder = Recorder::new(mechanism);
            recorder.global_bound(EXT.manager, 1, 90);
            recorder.round_trip_unanswered(&unanswered, 100);
            // What was recorded before it stays, and it comes after.
            assert_eq!(recorder.records.len(), 2);
            let record = &recorder.records[1];
            assert_eq!(record.member, "round_trip_unanswered");
            assert_eq!(record.mechanism_id, mechanism.0);
            assert_eq!(
                record.field("purpose").and_then(Native::as_str),
                Some("the offers and the selections")
            );
            assert_eq!(
                record.field("ended_by").and_then(Native::as_str),
                Some("out_of_time")
            );
        }
    }

    /// An offer that names the given mime types, made the selection.
    fn selected(recorder: &mut Recorder, offer: u64, mime_types: &[&str]) -> Option<u64> {
        recorder.offer_introduced(offer, 100);
        for mime_type in mime_types {
            recorder.mime_offered(offer, mime_type, 110);
        }
        recorder.selection(Which::Selection, 9, Some(offer), 120)
    }

    #[test]
    fn the_events_of_an_offer_are_recorded_under_the_protocols_own_names() {
        let mut recorder = recorder();
        assert_eq!(
            selected(&mut recorder, 7, &["text/plain", "text/html"]),
            None
        );
        let members: Vec<&str> = recorder.records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(members, ["data_offer", "offer", "offer", "selection"]);
        let introduced = &recorder.records[0];
        assert_eq!(introduced.mechanism_id, "ext-data-control");
        assert_eq!(introduced.resource.as_ref().unwrap().id, 7);
        assert_eq!(
            recorder.records[2]
                .field("mime_type")
                .and_then(Native::as_str),
            Some("text/html")
        );
        let selection = &recorder.records[3];
        assert_eq!(selection.field("offer").and_then(Native::as_u64), Some(7));
        assert_eq!(
            selection.field("seat_global").and_then(Native::as_u64),
            Some(9)
        );
        assert_eq!(selection.instrument_arrival_ns, 120);
        assert_eq!(
            recorder.offered_now(9, Which::Selection),
            Some(&["text/plain".to_owned(), "text/html".to_owned()][..])
        );
    }

    #[test]
    fn what_was_there_when_the_client_bound_is_marked_initial_and_a_change_is_not() {
        let mut recorder = recorder();
        // The selection the compositor sends in answer to get_data_device.
        selected(&mut recorder, 7, &["text/plain"]);
        assert!(
            recorder
                .records
                .iter()
                .all(|r| matches!(r.field(INITIAL_FIELD), Some(Native::Bool(true))))
        );
        let found = recorder.records.len();

        recorder.initial_state_taken();
        selected(&mut recorder, 11, &["text/plain"]);
        recorder.selection(Which::Selection, 9, None, 200);
        let watched = &recorder.records[found..];
        assert_eq!(watched.len(), 4);
        // A change the client watched has no such member at all.
        assert!(watched.iter().all(|r| r.field(INITIAL_FIELD).is_none()));
    }

    #[test]
    fn a_new_selection_hands_back_the_offer_it_replaced_and_an_empty_one_is_null() {
        let mut recorder = recorder();
        selected(&mut recorder, 7, &["text/plain"]);
        // The primary selection is another selection, and replaces nothing.
        assert_eq!(recorder.selection(Which::Primary, 9, Some(8), 130), None);
        assert_eq!(recorder.records.last().unwrap().member, "primary_selection");
        // A newer offer replaces the first, which the client then destroys.
        assert_eq!(selected(&mut recorder, 11, &["image/png"]), Some(7));
        // The same offer announced again replaces nothing.
        assert_eq!(recorder.selection(Which::Selection, 9, Some(11), 150), None);
        // Cleared: The event carries no offer, and the last one is handed back.
        assert_eq!(recorder.selection(Which::Selection, 9, None, 160), Some(11));
        assert!(matches!(
            recorder.records.last().unwrap().field("offer"),
            Some(Native::Null)
        ));
        assert_eq!(recorder.offered_now(9, Which::Selection), None);
        recorder.offer_gone(7);
    }

    #[test]
    fn a_read_takes_the_first_wanted_type_and_a_selection_with_none_is_said() {
        let mut recorder = recorder();
        selected(&mut recorder, 7, &["image/png", "text/plain"]);
        let wanted = recorder.read_wanted(Which::Selection, 7, &[], 200).unwrap();
        assert_eq!((wanted.read, wanted.mime_type.as_str()), (0, "text/plain"));
        // Reads are numbered in the order they were asked for.
        let image = recorder
            .read_wanted(Which::Selection, 7, &["image/png".to_owned()], 210)
            .unwrap();
        assert_eq!(image.read, 1);

        assert!(
            recorder
                .read_wanted(Which::Selection, 7, &["text/html".to_owned()], 220)
                .is_none()
        );
        let unread = recorder.records.last().unwrap();
        assert_eq!(unread.member, "content_not_read");
        assert_eq!(
            unread.field("offered").unwrap().to_text(),
            "[image/png, text/plain]"
        );
        assert!(
            unread
                .field("reason")
                .and_then(Native::as_str)
                .unwrap()
                .contains("asked for")
        );
    }

    #[test]
    fn what_was_read_is_recorded_with_three_times_and_no_content() {
        let mut recorder = Recorder::new(WLR.watch);
        selected(&mut recorder, 7, &["text/plain"]);
        let wanted = recorder.read_wanted(Which::Selection, 7, &[], 200).unwrap();
        recorder.receive_requested(&wanted, 300);
        let asked = recorder.records.last().unwrap();
        assert_eq!(asked.member, "receive");
        assert!(matches!(asked.kind, Kind::Op { .. }));
        assert_eq!(asked.stamp("requested").unwrap().value_ns, 300);

        let mut content = ContentRead::begin(ContentLimits {
            max_bytes: 1024,
            keep_bytes: 0,
            read_timeout: Duration::from_secs(1),
        });
        content.feed(b"a copied secret", 340);
        let seen = content.finish(Ended::EndOfData, 360);
        recorder.received(&wanted, 300, &seen);
        let received = recorder.records.last().unwrap();
        assert_eq!(received.mechanism_id, "wlr-data-control");
        assert_eq!(received.field("bytes").and_then(Native::as_u64), Some(15));
        assert_eq!(
            received
                .field("sha256")
                .and_then(Native::as_str)
                .map(str::len),
            Some(64)
        );
        assert!(!received.payload.to_text().contains("secret"));
        let stamps: Vec<(&str, u64)> = received
            .stamps
            .iter()
            .map(|s| (s.role.as_str(), s.value_ns))
            .collect();
        assert_eq!(
            stamps,
            [("requested", 300), ("first_byte", 340), ("ended", 360)]
        );
        assert_eq!(received.instrument_arrival_ns, 360);
    }

    #[test]
    fn a_set_records_what_it_offers_by_fingerprint_and_what_it_replaces() {
        let mut recorder = Recorder::new(EXT.set);
        selected(&mut recorder, 7, &["text/uri-list"]);
        let plan = SetPlan {
            which: Which::Selection,
            content: b"dsido clipboard marker".to_vec(),
            mime_types: vec!["text/plain".to_owned()],
            hold: Duration::from_secs(10),
            keep_bytes: 0,
        };
        recorder.set_asked(&plan, 9, 500);
        let action = recorder.records.last().unwrap();
        assert_eq!(action.mechanism_id, "set-ext-data-control");
        assert_eq!(action.field("bytes").and_then(Native::as_u64), Some(22));
        assert!(action.field("content_kept").is_none());
        assert!(!action.payload.to_text().contains("marker"));
        assert_eq!(
            action.field("replaces_mime_types").unwrap().to_text(),
            "[text/uri-list]"
        );
        assert_eq!(
            action.field("hold_ms").and_then(Native::as_u64),
            Some(10_000)
        );

        recorder.selection_set(Which::Primary, 9, 510, 525);
        let set = recorder.records.last().unwrap();
        assert_eq!(set.member, "set_primary_selection");
        assert_eq!(set.stamp("requested").unwrap().value_ns, 510);
        assert_eq!(set.stamp("sent").unwrap().value_ns, 525);

        recorder.send_asked("text/plain", 600, &Ok(22), 640);
        let asked_for = recorder.records.last().unwrap();
        assert_eq!(
            asked_for.field("bytes_written").and_then(Native::as_u64),
            Some(22)
        );
        assert_eq!(asked_for.stamp("written").unwrap().value_ns, 640);
        assert_eq!(asked_for.instrument_arrival_ns, 600);
        recorder.send_asked("text/plain", 700, &Err("Broken pipe".to_owned()), 701);
        assert!(
            recorder
                .records
                .last()
                .unwrap()
                .field("bytes_written")
                .and_then(Native::why_not_read)
                .is_some()
        );
        recorder.cancelled(800);
        recorder.released("cancelled", 2, 810);
        let released = recorder.records.last().unwrap();
        assert_eq!(
            released.field("how").and_then(Native::as_str),
            Some("cancelled")
        );
        assert_eq!(released.field("sends").and_then(Native::as_u64), Some(2));
    }

    #[test]
    fn the_two_protocols_are_named_apart() {
        assert_ne!(EXT, WLR);
        assert_eq!(EXT.manager, "ext_data_control_manager_v1");
        assert_eq!(WLR.manager, "zwlr_data_control_manager_v1");
        assert_eq!(Which::Selection.member(), "selection");
        assert_eq!(Which::Primary.member(), "primary_selection");
        let mut recorder = recorder();
        recorder.global_bound(EXT.manager, 1, 5);
        recorder.device_requested(9, 6);
        recorder.seat_name(9, "seat0", 7);
        recorder.finished(9, 8);
        let members: Vec<&str> = recorder.records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            ["global_bound", "get_data_device", "seat_name", "finished"]
        );
    }
}
