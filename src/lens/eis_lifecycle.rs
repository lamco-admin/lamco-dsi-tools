//! The life of one libei connection, read from the libei dissector's records.
//!
//! How long each step of opening it took, which devices the compositor
//! announced, and when and how the connection ended. Every time is the
//! difference of two stamps on the instrument's clock.
//!
//! When the connection closed, this says how long after the handshake and how
//! long after the last device event that was. It names no cause: Telling a
//! compositor that ended the connection from a portal session that ended takes
//! more than one capture.
//!
//! A connection goes through three things before input can be sent through
//! it: The compositor announces a seat, then devices on it, then resumes a
//! device. [`Reached`] says how far one connection got, and each of the three
//! has the time it took from the handshake. A connection that stayed open
//! with no seat is another thing than one that had a seat and devices and saw
//! none resumed, and both are another thing than one that closed: On KDE
//! 6.5.6, with another libei client already connected, one run held the
//! connection for 15 seconds with no seat and no device, and a run minutes
//! later had a seat and three devices.
//!
//! Between a device being announced and its being resumed there is, from
//! version 3 of `ei_device` on, a request of the client's: `ready`. The
//! instrument sends it and records that it did (`device_ready_sent`), and
//! [`EisLifecycle::ready_text`] says what a capture holds of it. A capture
//! with no such record is one of an earlier build or of a session whose
//! devices were at an earlier version, and is read as that and never as a
//! fault.

use serde::Serialize;

use crate::record::{Kind, Native, Record};

/// The members under which the dissector records the connection ending: the
/// compositor saying so, and the socket closing.
const DISCONNECTED: &str = "disconnected";
const STREAM_CLOSED: &str = "stream_closed";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct PhaseLength {
    pub name: String,
    /// The step ended when a person answered, so its length is theirs.
    pub awaits_person: bool,
    pub elapsed_ns: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct DeviceSeen {
    pub name: Option<String>,
    pub device_type: Option<String>,
    /// The version of the device's `ei_device` object. Absent in a capture
    /// of a build from before it was recorded.
    pub ei_device_version: Option<u64>,
    /// The interfaces the device has, of the six the instrument asks about.
    pub interfaces: Vec<String>,
}

/// The connection ending, as observed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Closure {
    /// `disconnected` when the compositor sent the event, `stream_closed` when
    /// the socket ended without one.
    pub observed_as: String,
    /// The reason in the record's own words.
    pub how: Option<String>,
    pub after_handshake_ns: Option<u64>,
    /// From the last device being announced, paused or resumed.
    pub after_last_device_event_ns: Option<u64>,
}

/// How far a connection got, as its records show.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reached {
    /// The connection closed while it was watched, whatever had come first.
    Closed,
    /// It stayed open and the compositor announced no seat. Without a seat
    /// there is nothing a device could be announced on.
    NoSeat,
    /// It stayed open and a seat was announced, and no device was resumed.
    /// `devices` says how many were announced, which can be none.
    SeatAndNoResume,
    /// A device was resumed, so input could be sent.
    DeviceResumed,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct EisLifecycle {
    pub remote_desktop_version: Option<u64>,
    pub phases: Vec<PhaseLength>,
    /// The length of the step that waited for a person.
    pub dialog_wait_ns: Option<u64>,
    /// The length of the libei handshake alone.
    pub handshake_ns: Option<u64>,
    /// How far the connection got.
    pub reached: Reached,
    /// Seats the compositor announced.
    pub seats: usize,
    /// From the end of the handshake to the first seat being announced, to
    /// the first device being announced, and to the first device being
    /// resumed. Each is absent when that never came, or when the handshake's
    /// end was not recorded.
    pub seat_after_handshake_ns: Option<u64>,
    pub first_device_after_handshake_ns: Option<u64>,
    pub first_resume_after_handshake_ns: Option<u64>,
    pub devices: Vec<DeviceSeen>,
    pub devices_resumed: usize,
    /// Devices the instrument sent `ei_device.ready` for, which a device of
    /// version 3 or later is not resumed without. None in a capture of a
    /// build from before the instrument sent it, and none where every
    /// device was at an earlier version.
    pub ready_sent: usize,
    /// libei events the compositor sent after the handshake.
    pub events_received: usize,
    /// Absent when the connection was still open at the end of the window.
    pub closure: Option<Closure>,
}

/// The members a connection's three arrivals are recorded under.
pub(crate) const SEAT_ADDED: &str = "seat_added";
pub(crate) const DEVICE_ADDED: &str = "device_added";
pub(crate) const DEVICE_RESUMED: &str = "device_resumed";
/// The member the instrument's `ei_device.ready` is recorded under.
pub(crate) const DEVICE_READY_SENT: &str = "device_ready_sent";
/// The `ei_device` version from which a device waits for `ready`, as the
/// protocol's text has it (libei 1.6.0, `proto/protocol.xml`, read on
/// 2026-12-03).
#[cfg(any(test, feature = "eis"))]
const READY_SINCE_VERSION: u64 = 3;
/// The step whose end the arrivals are counted from.
pub(crate) const HANDSHAKE_STEP: &str = "portal_handshake";

fn elapsed_ns(record: &Record) -> Option<u64> {
    record
        .stamp("phase_end")?
        .value_ns
        .checked_sub(record.stamp("phase_start")?.value_ns)
}

fn text(record: &Record, key: &str) -> Option<String> {
    record
        .field(key)
        .and_then(Native::as_str)
        .map(str::to_owned)
}

fn is_device_event(record: &Record) -> bool {
    matches!(
        record.member.as_str(),
        "device_added" | "device_paused" | "device_resumed" | "device_removed"
    )
}

/// When the handshake ended, which is what a connection's arrivals and its
/// closing are counted from.
pub(crate) fn handshake_end_ns(records: &[Record]) -> Option<u64> {
    records
        .iter()
        .find(|r| r.member == HANDSHAKE_STEP)
        .and_then(|r| r.stamp("phase_end"))
        .map(|stamp| stamp.value_ns)
}

/// The devices the compositor announced, each as its record describes it.
fn devices_seen(records: &[Record]) -> Vec<DeviceSeen> {
    records
        .iter()
        .filter(|r| r.member == "device_added")
        .map(|r| DeviceSeen {
            name: text(r, "name"),
            device_type: text(r, "device_type"),
            ei_device_version: r.field("ei_device_version").and_then(Native::as_u64),
            interfaces: match r.field("interfaces") {
                Some(Native::Map(pairs)) => pairs
                    .iter()
                    .filter(|(_, present)| matches!(present, Native::Bool(true)))
                    .map(|(interface, _)| interface.clone())
                    .collect(),
                _ => Vec::new(),
            },
        })
        .collect()
}

/// Summarize one connection's records.
pub(crate) fn summarize(records: &[Record]) -> EisLifecycle {
    let phase_records: Vec<&Record> = records
        .iter()
        .filter(|r| r.member.starts_with("portal_"))
        .collect();
    let phases: Vec<PhaseLength> = phase_records
        .iter()
        .map(|r| PhaseLength {
            name: text(r, "phase").unwrap_or_else(|| r.member.clone()),
            awaits_person: matches!(r.field("awaits_person"), Some(Native::Bool(true))),
            elapsed_ns: elapsed_ns(r),
        })
        .collect();
    let handshake_end_ns = handshake_end_ns(records);

    let devices = devices_seen(records);

    let closure = records
        .iter()
        .find(|r| r.member == DISCONNECTED || r.member == STREAM_CLOSED)
        .map(|closed| {
            let at_ns = closed.instrument_arrival_ns;
            let last_device_event_ns = records
                .iter()
                .filter(|r| is_device_event(r) && r.instrument_arrival_ns <= at_ns)
                .map(|r| r.instrument_arrival_ns)
                .max();
            Closure {
                observed_as: closed.member.clone(),
                how: text(closed, "how").or_else(|| text(closed, "reason")),
                after_handshake_ns: handshake_end_ns.and_then(|end| at_ns.checked_sub(end)),
                after_last_device_event_ns: last_device_event_ns
                    .and_then(|last| at_ns.checked_sub(last)),
            }
        });

    let first_after_handshake = |member: &str| {
        let arrived = records
            .iter()
            .find(|r| r.member == member)?
            .instrument_arrival_ns;
        arrived.checked_sub(handshake_end_ns?)
    };
    let seats = records.iter().filter(|r| r.member == SEAT_ADDED).count();
    let devices_resumed = records
        .iter()
        .filter(|r| r.member == DEVICE_RESUMED)
        .count();
    let reached = if closure.is_some() {
        Reached::Closed
    } else if devices_resumed > 0 {
        Reached::DeviceResumed
    } else if seats > 0 {
        Reached::SeatAndNoResume
    } else {
        Reached::NoSeat
    };

    EisLifecycle {
        reached,
        seats,
        seat_after_handshake_ns: first_after_handshake(SEAT_ADDED),
        first_device_after_handshake_ns: first_after_handshake(DEVICE_ADDED),
        first_resume_after_handshake_ns: first_after_handshake(DEVICE_RESUMED),
        remote_desktop_version: records
            .iter()
            .find(|r| r.member == "remote_desktop_version")
            .and_then(|r| r.field("version"))
            .and_then(Native::as_u64),
        dialog_wait_ns: phases
            .iter()
            .find(|p| p.awaits_person)
            .and_then(|p| p.elapsed_ns),
        handshake_ns: phases
            .iter()
            .find(|p| p.name == "handshake")
            .and_then(|p| p.elapsed_ns),
        phases,
        devices,
        devices_resumed,
        ready_sent: records
            .iter()
            .filter(|r| r.member == DEVICE_READY_SENT)
            .count(),
        events_received: records
            .iter()
            .filter(|r| matches!(r.kind, Kind::Event) && r.member != STREAM_CLOSED)
            .count(),
        closure,
    }
}

fn ms_after_handshake(after_ns: Option<u64>) -> String {
    after_ns.map_or_else(
        || "at a time that was not recorded".to_owned(),
        |ns| format!("{:.1} ms after the handshake", ns as f64 / 1e6),
    )
}

impl EisLifecycle {
    /// What arrived on the connection and when, in one sentence part: The
    /// seat, the first device and the first resume, each with its time from
    /// the handshake, or that it never came.
    pub(crate) fn arrivals_text(&self) -> String {
        if self.seats == 0 {
            // A device without a seat is not something libei allows, and a
            // record of one is said as it is all the same.
            return if self.devices.is_empty() {
                "no seat was announced, and so no device".to_owned()
            } else {
                format!(
                    "no seat was announced, and {} device(s) were, the first {}",
                    self.devices.len(),
                    ms_after_handshake(self.first_device_after_handshake_ns)
                )
            };
        }
        let seat = format!(
            "a seat was announced {}",
            ms_after_handshake(self.seat_after_handshake_ns)
        );
        if self.devices.is_empty() {
            return format!("{seat}, and no device was announced on it");
        }
        let devices = format!(
            "{} device(s) were announced, the first {}",
            self.devices.len(),
            ms_after_handshake(self.first_device_after_handshake_ns)
        );
        if self.devices_resumed == 0 {
            return format!("{seat}; {devices}; none was resumed");
        }
        format!(
            "{seat}; {devices}; {} resumed, the first {}",
            self.devices_resumed,
            ms_after_handshake(self.first_resume_after_handshake_ns)
        )
    }

    /// What the capture holds of the instrument's `ei_device.ready`, in one
    /// sentence. A capture with none is never said to be at fault for it:
    /// It says which of the reasons its records show.
    #[cfg(any(test, feature = "eis"))]
    pub(crate) fn ready_text(&self) -> String {
        if self.ready_sent > 0 {
            return format!(
                "Sent by the instrument for {} device(s), in answer to each one's done (a device \
                 of ei_device version {READY_SINCE_VERSION} or later is not resumed without it)",
                self.ready_sent
            );
        }
        if self.devices.is_empty() {
            return "Not sent, since no device was announced".to_owned();
        }
        let versions: Vec<u64> = self
            .devices
            .iter()
            .filter_map(|device| device.ei_device_version)
            .collect();
        if versions.len() < self.devices.len() {
            return "Not recorded, and neither is the devices' ei_device version: The capture \
                    was written by a build from before the instrument recorded either"
                .to_owned();
        }
        match versions.iter().max() {
            Some(highest) if *highest < READY_SINCE_VERSION => format!(
                "Not sent, since the devices were announced at ei_device version {highest}, \
                 which has no such request"
            ),
            _ => format!(
                "Not recorded, though a device was announced at ei_device version \
                 {READY_SINCE_VERSION} or later"
            ),
        }
    }

    /// The one statement of how far the connection got. `watched_ns` is how
    /// long it was watched after the handshake, when that is known: "Within
    /// the window" means nothing without the window's length.
    pub(crate) fn reached_text(&self, watched_ns: Option<u64>) -> String {
        let watched = watched_ns.map_or_else(
            || "the time it was watched".to_owned(),
            |ns| {
                format!(
                    "the {:.1} s it was watched after the handshake",
                    ns as f64 / 1e9
                )
            },
        );
        match self.reached {
            Reached::Closed => {
                let closure = self.closure.as_ref();
                let after = closure
                    .and_then(|c| c.after_handshake_ns)
                    .map_or_else(String::new, |ns| {
                        format!(" {:.0} ms after the handshake", ns as f64 / 1e6)
                    });
                let seen_as = closure.map_or_else(String::new, |c| {
                    format!(
                        " (observed as {}{})",
                        c.observed_as,
                        c.how
                            .as_ref()
                            .map_or_else(String::new, |how| format!(": {how}"))
                    )
                });
                format!(
                    "the libei connection closed{after}{seen_as}; before it closed, {}",
                    self.arrivals_text()
                )
            }
            Reached::NoSeat => format!(
                "a libei connection was opened and stayed open, and the compositor announced no \
                 seat in {watched}: With no seat no device can be announced, so nothing could \
                 have been sent through it"
            ),
            Reached::SeatAndNoResume => format!(
                "a libei connection was opened and stayed open; {}, in {watched}",
                self.arrivals_text()
            ),
            Reached::DeviceResumed => format!(
                "a libei connection was opened and stayed open; {}",
                self.arrivals_text()
            ),
        }
    }
}

/// Each device with what it has, and what was done about `ready`.
#[cfg(feature = "eis")]
fn print_devices(lifecycle: &EisLifecycle) {
    for device in &lifecycle.devices {
        println!(
            "  {} ({}): {}",
            device.name.as_deref().unwrap_or("(no name)"),
            device.device_type.as_deref().unwrap_or("?"),
            device.interfaces.join(", ")
        );
    }
    println!("ei_device.ready: {}", lifecycle.ready_text());
}

/// The lifecycle as text. `window_secs` is how long the connection was kept
/// open for.
#[cfg(feature = "eis")]
pub(crate) fn print(lifecycle: &EisLifecycle, records: &[Record], window_secs: u64) {
    let ms =
        |ns: Option<u64>| ns.map_or_else(|| "?".to_owned(), |ns| format!("{:.1}", ns as f64 / 1e6));

    match lifecycle.remote_desktop_version {
        Some(version) => println!("RemoteDesktop portal: version {version}"),
        None => println!("RemoteDesktop portal: version not recorded"),
    }
    println!("Opening the connection:");
    // The steps are the records whose member starts with `portal_`, in the
    // order `summarize` read them in.
    let steps = records.iter().filter(|r| r.member.starts_with("portal_"));
    for (phase, step) in lifecycle.phases.iter().zip(steps) {
        let person = if phase.awaits_person {
            format!(
                "   {}",
                super::restore_token::person_step_note(records, step)
            )
        } else {
            String::new()
        };
        println!(
            "  {:<16} {:>10} ms{person}",
            phase.name,
            ms(phase.elapsed_ns)
        );
    }

    println!(
        "Seats announced: {}{}",
        lifecycle.seats,
        if lifecycle.seats == 0 {
            String::new()
        } else {
            format!(
                ", the first {}",
                ms_after_handshake(lifecycle.seat_after_handshake_ns)
            )
        }
    );
    println!(
        "Devices announced: {}{}",
        lifecycle.devices.len(),
        if lifecycle.devices.is_empty() {
            String::new()
        } else {
            format!(
                ", the first {}",
                ms_after_handshake(lifecycle.first_device_after_handshake_ns)
            )
        }
    );
    print_devices(lifecycle);
    println!(
        "Devices resumed: {}{}",
        lifecycle.devices_resumed,
        if lifecycle.devices_resumed == 0 {
            String::new()
        } else {
            format!(
                ", the first {}",
                ms_after_handshake(lifecycle.first_resume_after_handshake_ns)
            )
        }
    );
    println!("libei events received: {}", lifecycle.events_received);

    match &lifecycle.closure {
        None => {
            println!("Connection: still open when the {window_secs} second window ended");
            match lifecycle.reached {
                Reached::NoSeat => println!(
                    "  No seat was announced in the window. That is another thing than devices \
                     that were announced and not resumed: With no seat there is nothing to \
                     announce a device on. A compositor may hand the seat out later, or to one \
                     libei client at a time."
                ),
                Reached::SeatAndNoResume => println!(
                    "  A seat was announced and no device was resumed in the window, so input \
                     could not have been sent through this connection yet."
                ),
                Reached::Closed | Reached::DeviceResumed => {}
            }
        }
        Some(closure) => {
            println!(
                "Connection closed ({}{}): {} ms after the handshake, {} ms after the last device \
                 event",
                closure.observed_as,
                closure
                    .how
                    .as_ref()
                    .map_or_else(String::new, |how| format!(", {how}")),
                ms(closure.after_handshake_ns),
                ms(closure.after_last_device_event_ns)
            );
            println!("  This is what was observed. No cause is named here.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Initiative;
    use crate::timing::{ClockSource, Stamp};

    const MECHANISM: (&str, &str) = ("eis", "input.eis");

    fn phase(name: &str, awaits_person: bool, start_ns: u64, end_ns: u64) -> Record {
        let stamp = |role: &str, value_ns: u64| Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        let mut record = Record::observed_at(
            MECHANISM,
            &format!("portal_{name}"),
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(vec![
                ("phase".to_owned(), Native::Str(name.to_owned())),
                ("awaits_person".to_owned(), Native::Bool(awaits_person)),
            ]),
            end_ns,
        );
        record.stamps = vec![stamp("phase_start", start_ns), stamp("phase_end", end_ns)];
        record
    }

    fn event(member: &str, fields: Vec<(&str, Native)>, arrival_ns: u64) -> Record {
        Record::observed_at(
            MECHANISM,
            member,
            Kind::Event,
            Native::Map(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()),
            arrival_ns,
        )
    }

    const MS: u64 = 1_000_000;

    /// A connection opened with an 8.5 second dialog, two devices, and the
    /// handshake ending at 9 seconds.
    fn opened() -> Vec<Record> {
        vec![
            phase("connect_portal", false, 0, 20 * MS),
            phase("create_session", false, 20 * MS, 50 * MS),
            phase("select_devices", false, 50 * MS, 60 * MS),
            phase("start", true, 60 * MS, 8_560 * MS),
            phase("connect_to_eis", false, 8_560 * MS, 8_570 * MS),
            phase("handshake", false, 8_570 * MS, 9_000 * MS),
            Record::observed_at(
                MECHANISM,
                "remote_desktop_version",
                Kind::Snapshot,
                Native::Map(vec![("version".to_owned(), Native::U32(2))]),
                9_000 * MS,
            ),
            event("seat_added", vec![], 9_010 * MS),
            event(
                "device_added",
                vec![
                    ("name", Native::Str("virtual pointer".to_owned())),
                    ("device_type", Native::Str("Virtual".to_owned())),
                    (
                        "interfaces",
                        Native::Map(vec![
                            ("pointer".to_owned(), Native::Bool(true)),
                            ("keyboard".to_owned(), Native::Bool(false)),
                            ("button".to_owned(), Native::Bool(true)),
                        ]),
                    ),
                ],
                9_100 * MS,
            ),
            event(
                "device_resumed",
                vec![("serial", Native::U64(4))],
                9_160 * MS,
            ),
        ]
    }

    #[test]
    fn the_dialog_wait_is_its_own_figure_and_is_in_no_other() {
        let lifecycle = summarize(&opened());
        assert_eq!(lifecycle.remote_desktop_version, Some(2));
        assert_eq!(lifecycle.dialog_wait_ns, Some(8_500 * MS));
        assert_eq!(lifecycle.handshake_ns, Some(430 * MS));
        assert_eq!(lifecycle.phases.len(), 6);
        assert_eq!(
            lifecycle.phases.iter().filter(|p| p.awaits_person).count(),
            1
        );
    }

    #[test]
    fn devices_are_read_from_their_records() {
        let lifecycle = summarize(&opened());
        assert_eq!(
            lifecycle.devices,
            [DeviceSeen {
                name: Some("virtual pointer".to_owned()),
                device_type: Some("Virtual".to_owned()),
                ei_device_version: None,
                interfaces: vec!["pointer".to_owned(), "button".to_owned()],
            }]
        );
        assert_eq!(lifecycle.devices_resumed, 1);
        // seat_added, device_added, device_resumed. Phases and the version
        // record are not libei events.
        assert_eq!(lifecycle.events_received, 3);
        assert!(lifecycle.closure.is_none());
    }

    #[test]
    fn a_close_is_reported_as_an_interval_and_names_no_cause() {
        let mut records = opened();
        records.push(Record::observed_at(
            MECHANISM,
            "stream_closed",
            Kind::Event,
            Native::Map(vec![(
                "how".to_owned(),
                Native::Str("end_of_stream".to_owned()),
            )]),
            9_800 * MS,
        ));

        let lifecycle = summarize(&records);
        assert_eq!(
            lifecycle.closure,
            Some(Closure {
                observed_as: "stream_closed".to_owned(),
                how: Some("end_of_stream".to_owned()),
                after_handshake_ns: Some(800 * MS),
                after_last_device_event_ns: Some(640 * MS),
            })
        );
        // The socket closing is not a libei event.
        assert_eq!(lifecycle.events_received, 3);

        let json = serde_json::to_string(&lifecycle).unwrap().to_lowercase();
        for cause in ["mutter", "kwin", "bug", "likely", "premature"] {
            assert!(!json.contains(cause), "the summary names a cause: {cause}");
        }
    }

    #[test]
    fn a_disconnect_event_from_the_compositor_keeps_its_reason() {
        let mut records = opened();
        records.push(event(
            "disconnected",
            vec![("reason", Native::Str("Disconnected".to_owned()))],
            9_500 * MS,
        ));
        let closure = summarize(&records).closure.unwrap();
        assert_eq!(closure.observed_as, "disconnected");
        assert_eq!(closure.how.as_deref(), Some("Disconnected"));
        assert_eq!(closure.after_handshake_ns, Some(500 * MS));
    }

    /// The connection of `opened` as a build that sends `ready` records it,
    /// with the device at the given `ei_device` version.
    fn opened_at_version(version: u32) -> Vec<Record> {
        let mut records = opened();
        let added = records
            .iter()
            .position(|r| r.member == "device_added")
            .unwrap();
        let Native::Map(fields) = &mut records[added].payload else {
            panic!("the device's payload is no map");
        };
        fields.push(("ei_device_version".to_owned(), Native::U32(version)));
        if version >= 3 {
            let mut ready = Record::observed_at(
                MECHANISM,
                "device_ready_sent",
                Kind::Op {
                    initiative: Initiative::ProtocolPush,
                },
                Native::Map(vec![
                    (
                        "request".to_owned(),
                        Native::Str("ei_device.ready".to_owned()),
                    ),
                    ("ei_device_version".to_owned(), Native::U32(version)),
                ]),
                9_101 * MS,
            );
            ready.stamps = vec![
                Stamp {
                    clock: ClockSource::InstrumentArrival,
                    value_ns: 9_100 * MS + 500_000,
                    role: "requested".to_owned(),
                },
                Stamp {
                    clock: ClockSource::InstrumentArrival,
                    value_ns: 9_101 * MS,
                    role: "sent".to_owned(),
                },
            ];
            records.insert(added + 1, ready);
        }
        records
    }

    #[test]
    fn the_ready_the_instrument_sent_is_counted_and_is_no_event_of_the_compositors() {
        let lifecycle = summarize(&opened_at_version(3));
        assert_eq!(lifecycle.ready_sent, 1);
        assert_eq!(lifecycle.devices[0].ei_device_version, Some(3));
        // Three events still: The request is the instrument's own.
        assert_eq!(lifecycle.events_received, 3);
        assert_eq!(lifecycle.reached, Reached::DeviceResumed);
        // The arrivals and their times are what they were without it.
        let before = summarize(&opened());
        assert_eq!(
            lifecycle.reached_text(Some(15_000 * MS)),
            before.reached_text(Some(15_000 * MS))
        );
        assert!(
            lifecycle
                .ready_text()
                .starts_with("Sent by the instrument for 1 device(s)"),
            "{}",
            lifecycle.ready_text()
        );
        let json = serde_json::to_value(&lifecycle).unwrap();
        assert_eq!(json["ready_sent"], 1);
        assert_eq!(json["devices"][0]["ei_device_version"], 3);
    }

    #[test]
    fn a_capture_with_no_ready_is_an_earlier_build_or_an_earlier_version_and_no_fault() {
        // A capture from before the instrument sent or recorded it.
        let earlier = summarize(&opened());
        assert_eq!(earlier.ready_sent, 0);
        assert_eq!(earlier.devices[0].ei_device_version, None);
        assert_eq!(earlier.reached, Reached::DeviceResumed);
        assert!(
            earlier
                .ready_text()
                .contains("written by a build from before the instrument recorded either"),
            "{}",
            earlier.ready_text()
        );
        // A session whose devices are at version 2, which has no request.
        let older = summarize(&opened_at_version(2));
        assert_eq!(older.ready_sent, 0);
        assert_eq!(older.reached, Reached::DeviceResumed);
        assert_eq!(
            older.ready_text(),
            "Not sent, since the devices were announced at ei_device version 2, which has no \
             such request"
        );
        // No device at all.
        assert_eq!(
            summarize(&opened_with_no_seat()).ready_text(),
            "Not sent, since no device was announced"
        );
        for said in [earlier.ready_text(), older.ready_text()] {
            for word in ["fault", "failed", "broken", "missing"] {
                assert!(!said.contains(word), "{said}");
            }
        }
    }

    fn of_fixture(text: &str) -> EisLifecycle {
        let capture = crate::capture::parse(text, "fixture").unwrap();
        let records: Vec<Record> = capture
            .records
            .into_iter()
            .filter(|r| r.mechanism_id == "eis")
            .collect();
        summarize(&records)
    }

    #[test]
    fn a_stored_capture_from_before_the_ready_is_read_as_it_always_was() {
        // Written in the form of a build that neither sent nor recorded it.
        let earlier = of_fixture(include_str!("../../tests/fixtures/captures/gnome.json"));
        assert_eq!(earlier.reached, Reached::DeviceResumed);
        assert_eq!((earlier.devices.len(), earlier.devices_resumed), (2, 2));
        assert_eq!(earlier.ready_sent, 0);
        assert!(
            earlier
                .devices
                .iter()
                .all(|d| d.ei_device_version.is_none())
        );
        assert!(earlier.ready_text().starts_with("Not recorded"));

        // The same devices at version 3, each told ready before its resume.
        let later = of_fixture(include_str!(
            "../../tests/fixtures/captures/eis-probe-ready.json"
        ));
        assert_eq!(later.reached, Reached::DeviceResumed);
        assert_eq!((later.devices.len(), later.devices_resumed), (2, 2));
        assert_eq!(later.ready_sent, 2);
        assert!(later.devices.iter().all(|d| d.ei_device_version == Some(3)));
        // The request is no event of the compositor's: Five events in each.
        assert_eq!(earlier.events_received, later.events_received);
    }

    /// The connection of `opened`, cut down to what a compositor sent that
    /// gave no seat: The steps and the version record, and nothing after.
    fn opened_with_no_seat() -> Vec<Record> {
        opened()
            .into_iter()
            .filter(|r| !matches!(r.kind, Kind::Event))
            .collect()
    }

    #[test]
    fn each_arrival_has_its_time_from_the_handshake() {
        let lifecycle = summarize(&opened());
        assert_eq!(lifecycle.reached, Reached::DeviceResumed);
        assert_eq!(lifecycle.seats, 1);
        assert_eq!(lifecycle.seat_after_handshake_ns, Some(10 * MS));
        assert_eq!(lifecycle.first_device_after_handshake_ns, Some(100 * MS));
        assert_eq!(lifecycle.first_resume_after_handshake_ns, Some(160 * MS));
        assert_eq!(
            lifecycle.reached_text(Some(15_000 * MS)),
            "a libei connection was opened and stayed open; a seat was announced 10.0 ms after \
             the handshake; 1 device(s) were announced, the first 100.0 ms after the handshake; \
             1 resumed, the first 160.0 ms after the handshake"
        );
        let json = serde_json::to_value(&lifecycle).unwrap();
        assert_eq!(json["reached"], "device_resumed");
        assert_eq!(json["seat_after_handshake_ns"], 10 * MS);
    }

    #[test]
    fn an_open_connection_with_no_seat_is_not_one_with_devices_left_paused() {
        // As on KDE 6.5.6 with another libei client connected: Held open for
        // the window with no seat and no device.
        let no_seat = summarize(&opened_with_no_seat());
        assert_eq!(no_seat.reached, Reached::NoSeat);
        assert_eq!(no_seat.seats, 0);
        assert_eq!(
            (
                no_seat.seat_after_handshake_ns,
                no_seat.first_device_after_handshake_ns,
                no_seat.first_resume_after_handshake_ns
            ),
            (None, None, None)
        );
        assert!(no_seat.closure.is_none());
        let said = no_seat.reached_text(Some(15_000 * MS));
        assert!(
            said.contains("announced no seat in the 15.0 s it was watched after the handshake"),
            "{said}"
        );
        assert!(
            said.contains("With no seat no device can be announced"),
            "{said}"
        );

        // A seat and a device, and no resume.
        let paused: Vec<Record> = opened()
            .into_iter()
            .filter(|r| r.member != "device_resumed")
            .collect();
        let no_resume = summarize(&paused);
        assert_eq!(no_resume.reached, Reached::SeatAndNoResume);
        assert_eq!(no_resume.seat_after_handshake_ns, Some(10 * MS));
        assert_eq!(no_resume.first_device_after_handshake_ns, Some(100 * MS));
        assert_eq!(no_resume.first_resume_after_handshake_ns, None);
        let said = no_resume.reached_text(Some(15_000 * MS));
        assert!(
            said.contains("a seat was announced 10.0 ms after the handshake"),
            "{said}"
        );
        assert!(
            said.contains("1 device(s) were announced, the first 100.0 ms after the handshake"),
            "{said}"
        );
        assert!(said.contains("none was resumed, in the 15.0 s"), "{said}");
        assert_ne!(said, no_seat.reached_text(Some(15_000 * MS)));

        // A seat and nothing on it.
        let bare: Vec<Record> = opened()
            .into_iter()
            .filter(|r| !is_device_event(r))
            .collect();
        let seat_only = summarize(&bare);
        assert_eq!(seat_only.reached, Reached::SeatAndNoResume);
        assert!(
            seat_only
                .reached_text(None)
                .contains("and no device was announced on it, in the time it was watched")
        );
    }

    #[test]
    fn a_closed_connection_says_what_had_arrived_before_it_closed() {
        let closed = |how: &str, at_ns: u64| {
            Record::observed_at(
                MECHANISM,
                "stream_closed",
                Kind::Event,
                Native::Map(vec![("how".to_owned(), Native::Str(how.to_owned()))]),
                at_ns,
            )
        };
        let mut early = opened_with_no_seat();
        early.push(closed("end_of_stream", 9_050 * MS));
        let lifecycle = summarize(&early);
        // Closed is its own state, whatever had or had not arrived.
        assert_eq!(lifecycle.reached, Reached::Closed);
        assert_eq!(
            lifecycle.reached_text(Some(15_000 * MS)),
            "the libei connection closed 50 ms after the handshake (observed as stream_closed: \
             end_of_stream); before it closed, no seat was announced, and so no device"
        );

        let mut late = opened();
        late.push(closed("end_of_stream", 9_800 * MS));
        let lifecycle = summarize(&late);
        assert_eq!(lifecycle.reached, Reached::Closed);
        let said = lifecycle.reached_text(None);
        assert!(said.contains("closed 800 ms after the handshake"), "{said}");
        assert!(
            said.contains("before it closed, a seat was announced 10.0 ms"),
            "{said}"
        );
        assert!(
            said.contains("1 resumed, the first 160.0 ms after the handshake"),
            "{said}"
        );
    }

    #[test]
    fn an_arrival_has_no_time_when_the_handshakes_end_was_not_recorded() {
        let records: Vec<Record> = opened()
            .into_iter()
            .filter(|r| r.member != "portal_handshake")
            .collect();
        let lifecycle = summarize(&records);
        assert_eq!(lifecycle.reached, Reached::DeviceResumed);
        assert_eq!(lifecycle.seat_after_handshake_ns, None);
        assert!(
            lifecycle
                .arrivals_text()
                .contains("a seat was announced at a time that was not recorded")
        );
    }

    #[test]
    fn a_close_before_any_device_has_no_device_interval() {
        let records = vec![
            phase("handshake", false, 0, 100 * MS),
            Record::observed_at(
                MECHANISM,
                "stream_closed",
                Kind::Event,
                Native::Map(vec![(
                    "how".to_owned(),
                    Native::Str("end_of_stream".to_owned()),
                )]),
                150 * MS,
            ),
        ];
        let closure = summarize(&records).closure.unwrap();
        assert_eq!(closure.after_handshake_ns, Some(50 * MS));
        assert_eq!(closure.after_last_device_event_ns, None);
    }
}
