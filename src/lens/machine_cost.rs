//! What the machine and the compositor spent while a capture was taken, read
//! from the `machine_state` records a capture holds.
//!
//! Each such record holds counters as the kernel keeps them: The time all
//! processors spent in each state since boot, and the processor time of the
//! compositor's process, both in clock ticks, with
//! the tick rate beside them. Here the first reading is subtracted from the
//! last, which is the one thing a counter is for. A figure is given only
//! when both readings hold what it needs, and a refusal says what was
//! missing. Nothing here is a verdict: There is no threshold and no finding.
//!
//! The process is the one the capture says it found, and every output says
//! how: The holder of the server end of the instrument's own Wayland
//! connection (`found_by` `connection_peer`), else the holder of the
//! listening socket (`listening_holder`, with the capture's reason the first
//! took none), or the process that made the socket, which `SO_PEERCRED`
//! names, where neither took one (`socket_creator`, with both reasons). A
//! capture of a build from before the lookups has no `found_by`, and its
//! process is the socket's creator. Where a holder was taken and the
//! socket's creator is another process, that one is named beside it. Every output names a process by its
//! number and by the name its stat file gave, so that a wrapper that made the
//! socket for a compositor is seen to be one.
//!
//! The seconds and the share of one processor are worked out from the ticks
//! and the tick rate of the capture, and every output of them stands beside
//! the ticks they came from.

use std::fmt::Write;

use serde::Serialize;

use super::soak::{MACHINE_MECHANISM, MACHINE_MEMBER};
use crate::record::{Native, Record};

/// What a reading's `when` says of a reading taken in a quiet window before
/// the capture (`dsisee capture observe --quiet-reference`), when nothing was
/// capturing: The two ends of it. They belong to no run, so the figures of
/// [`over_window`] leave them out, and [`per_frame`] sets them against the
/// run's.
pub(crate) const REFERENCE_START: &str = "reference_start";
pub(crate) const REFERENCE_END: &str = "reference_end";

/// The states of the first line of `/proc/stat` that together are all of a
/// processor's time. `guest` and `guest_nice` are left out, since the kernel
/// counts them inside `user` and `nice` as well.
const STATES: [&str; 8] = [
    "user", "nice", "system", "idle", "iowait", "irq", "softirq", "steal",
];

/// One reading of the machine's state, by where it is in the capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Reading {
    /// The record's index in the capture.
    pub record: usize,
    /// `start`, `end` or `interval`, as the record says.
    pub when: String,
    pub arrival_ns: u64,
}

/// What the compositor's process spent between two readings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct ProcessSpent {
    pub pid: i64,
    /// The name its stat file gave, which the kernel cuts at 15 bytes.
    pub comm: Option<String>,
    pub user_ticks: u64,
    pub system_ticks: u64,
    /// Both together as seconds, where the capture holds the tick rate.
    pub seconds: Option<f64>,
    /// Those seconds over the time between the two readings: 1.0 is one
    /// processor busy throughout.
    pub of_one_processor: Option<f64>,
}

/// What all processors together spent between two readings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MachineSpent {
    /// Time a virtual machine's processors were ready and the host ran
    /// something else.
    pub steal_ticks: u64,
    /// The ticks of every state together.
    pub total_ticks: u64,
    pub steal_share: Option<f64>,
    pub user_ticks: u64,
    pub system_ticks: u64,
    pub idle_ticks: u64,
    pub iowait_ticks: u64,
}

/// A process by its number and the name the capture holds for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NamedProcess {
    pub pid: i64,
    pub comm: Option<String>,
}

/// What was spent from the first reading of a capture to its last.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Spent {
    pub from: Reading,
    pub to: Reading,
    /// How many readings the capture holds, the two included.
    pub readings: usize,
    /// Between the arrival of the two readings, on the instrument's clock.
    pub elapsed_ns: u64,
    pub clock_ticks_per_second: Option<u64>,
    /// How the last reading says its process was found: `connection_peer`,
    /// `listening_holder` or `socket_creator`. Absent for a capture of a
    /// build before the lookup, whose process is the socket's creator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compositor_found_by: Option<String>,
    /// Why no holder of the connection's server end was taken, where none
    /// was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not_connection_peer: Option<String>,
    /// Why no holder of the listening socket was taken, where the socket's
    /// creator was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not_listening_holder: Option<String>,
    /// The process that made the socket, where the process taken is a holder
    /// of the connection's server end or of the listening socket and another
    /// one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub socket_creator: Option<NamedProcess>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compositor_process: Option<ProcessSpent>,
    /// Why no figure of the process is given, when none is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compositor_process_not_given: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineSpent>,
    /// Why no figure of the machine is given, when none is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_not_given: Option<String>,
}

/// A counter of a record, or why the record does not give it.
fn counter(record: &Record, path: &[&str]) -> Result<u64, String> {
    let name = path.join(".");
    match record.payload.at(path) {
        Some(value) => value.as_u64().ok_or_else(|| {
            value.why_not_read().map_or_else(
                || format!("`{name}` is no number"),
                |why| format!("`{name}` was not read ({why})"),
            )
        }),
        None => match record.field(path[0]).and_then(Native::why_not_read) {
            Some(why) => Err(format!("`{}` was not read ({why})", path[0])),
            None => Err(format!("the record holds no `{name}`")),
        },
    }
}

/// The last counter less the first. A counter that went backward is one
/// that was started anew, and gives no difference.
fn spent(first: &Record, last: &Record, path: &[&str]) -> Result<u64, String> {
    let (from, to) = (
        counter(first, path).map_err(|why| format!("at the first reading, {why}"))?,
        counter(last, path).map_err(|why| format!("at the last reading, {why}"))?,
    );
    to.checked_sub(from).ok_or_else(|| {
        format!(
            "`{}` is lower at the last reading ({to}) than at the first ({from})",
            path.join(".")
        )
    })
}

fn process_spent(
    first: &Record,
    last: &Record,
    ticks_per_second: Option<u64>,
    elapsed_ns: u64,
) -> Result<ProcessSpent, String> {
    const PROCESS: &str = "compositor_process";
    let pid_of = |record: &Record, which: &str| {
        counter(record, &[PROCESS, "pid"])
            .map(|pid| i64::try_from(pid).unwrap_or(i64::MAX))
            .map_err(|why| format!("at the {which} reading, {why}"))
    };
    let (pid, pid_last) = (pid_of(first, "first")?, pid_of(last, "last")?);
    // One number and one start time are one process. A number alone is
    // not, since the kernel gives a number out again.
    let (started, started_last) = (
        counter(first, &[PROCESS, "starttime_ticks"])
            .map_err(|why| format!("at the first reading, {why}"))?,
        counter(last, &[PROCESS, "starttime_ticks"])
            .map_err(|why| format!("at the last reading, {why}"))?,
    );
    if pid != pid_last || started != started_last {
        return Err(format!(
            "the two readings are of two processes (pid {pid} started at tick {started}, and pid \
             {pid_last} started at tick {started_last})"
        ));
    }
    let user_ticks = spent(first, last, &[PROCESS, "utime_ticks"])?;
    let system_ticks = spent(first, last, &[PROCESS, "stime_ticks"])?;
    let seconds = ticks_per_second
        .filter(|rate| *rate > 0)
        .map(|rate| (user_ticks + system_ticks) as f64 / rate as f64);
    Ok(ProcessSpent {
        pid,
        comm: last
            .payload
            .at(&[PROCESS, "comm"])
            .and_then(Native::as_str)
            .map(str::to_owned),
        user_ticks,
        system_ticks,
        seconds,
        of_one_processor: seconds
            .filter(|_| elapsed_ns > 0)
            .map(|seconds| seconds / (elapsed_ns as f64 / 1e9)),
    })
}

fn machine_spent(first: &Record, last: &Record) -> Result<MachineSpent, String> {
    const CPU: &str = "cpu_ticks";
    let state = |name: &str| spent(first, last, &[CPU, name]);
    let steal_ticks = state("steal")?;
    let mut total_ticks = 0u64;
    for name in STATES {
        total_ticks = total_ticks.saturating_add(state(name)?);
    }
    Ok(MachineSpent {
        steal_ticks,
        total_ticks,
        steal_share: (total_ticks > 0).then(|| steal_ticks as f64 / total_ticks as f64),
        user_ticks: state("user")?,
        system_ticks: state("system")?,
        idle_ticks: state("idle")?,
        iowait_ticks: state("iowait")?,
    })
}

/// Whether a reading was taken in the quiet window and not in the run.
fn is_reference(record: &Record) -> bool {
    matches!(
        record.field("when").and_then(Native::as_str),
        Some(REFERENCE_START | REFERENCE_END)
    )
}

/// What a capture's readings of the machine's state say was spent from the
/// first of them to the last, by arrival. Nothing comes back for a capture
/// with no reading that has the counters as members, which is one with no
/// `machine_state` record or one written before the counters were: Nothing
/// is said of such a capture.
pub(crate) fn over_window(records: &[Record]) -> Option<Spent> {
    let mut readings: Vec<(usize, &Record)> = records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.mechanism_id == MACHINE_MECHANISM && r.member == MACHINE_MEMBER)
        .filter(|(_, r)| r.field("cpu_ticks").is_some() || r.field("compositor_process").is_some())
        .filter(|(_, r)| !is_reference(r))
        .collect();
    readings.sort_by_key(|(_, r)| r.instrument_arrival_ns);
    let (&(first_at, first), &(last_at, last)) = (readings.first()?, readings.last()?);
    let reading = |index: usize, record: &Record| Reading {
        record: index,
        when: record
            .field("when")
            .and_then(Native::as_str)
            .unwrap_or("")
            .to_owned(),
        arrival_ns: record.instrument_arrival_ns,
    };
    let elapsed_ns = last
        .instrument_arrival_ns
        .saturating_sub(first.instrument_arrival_ns);
    let rate = |record: &Record| {
        record
            .field("clock_ticks_per_second")
            .and_then(Native::as_u64)
    };
    let clock_ticks_per_second = rate(first).filter(|first| rate(last) == Some(*first));
    let (process, machine) = if first_at == last_at {
        let one = "the capture holds one reading of the machine's state, and what was spent is \
                   the difference of two";
        (Err(one.to_owned()), Err(one.to_owned()))
    } else {
        (
            process_spent(first, last, clock_ticks_per_second, elapsed_ns),
            machine_spent(first, last),
        )
    };
    let text_at = |path: &[&str]| {
        last.payload
            .at(path)
            .and_then(Native::as_str)
            .map(str::to_owned)
    };
    let compositor_found_by = text_at(&["compositor_process", "found_by"]);
    let taken_pid = last
        .payload
        .at(&["compositor_process", "pid"])
        .and_then(Native::as_u64);
    let socket_creator = last
        .payload
        .at(&["socket_creator", "pid"])
        .and_then(Native::as_u64)
        .filter(|pid| {
            matches!(
                compositor_found_by.as_deref(),
                Some("connection_peer" | "listening_holder")
            ) && Some(*pid) != taken_pid
        })
        .map(|pid| NamedProcess {
            pid: i64::try_from(pid).unwrap_or(i64::MAX),
            comm: text_at(&["socket_creator", "comm"]),
        });
    let (compositor_process, compositor_process_not_given) = match process {
        Ok(spent) => (Some(spent), None),
        Err(why) => (None, Some(why)),
    };
    let (machine, machine_not_given) = match machine {
        Ok(spent) => (Some(spent), None),
        Err(why) => (None, Some(why)),
    };
    Some(Spent {
        from: reading(first_at, first),
        to: reading(last_at, last),
        readings: readings.len(),
        elapsed_ns,
        clock_ticks_per_second,
        why_not_connection_peer: text_at(&["compositor_process", "why_not_connection_peer"]),
        why_not_listening_holder: text_at(&["compositor_process", "why_not_listening_holder"]),
        compositor_found_by,
        socket_creator,
        compositor_process,
        compositor_process_not_given,
        machine,
        machine_not_given,
    })
}

/// What the compositor's process spent over one window, between two
/// readings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct WindowCost {
    pub from_record: usize,
    pub to_record: usize,
    /// Between the arrival of the two readings, on the instrument's clock.
    pub elapsed_ns: u64,
    /// Ticks in user and in system mode together.
    pub ticks: u64,
}

/// What the compositor spent for each frame a capture took, set against what
/// it spends over the same time unasked: The run's ticks, the ticks of a
/// quiet window before it in which nothing was capturing, and the frames the
/// run delivered. Every figure is worked out from the counters of the
/// readings, and a figure that cannot be is absent with why. It is no verdict
/// and raises no finding.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct FrameCost {
    /// The frames or buffers the run delivered.
    pub frames: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<WindowCost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<WindowCost>,
    pub clock_ticks_per_second: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<NamedProcess>,
    /// The run's ticks less the quiet window's rate over the run's time. It
    /// is below zero where the compositor spent less during the run than it
    /// does unasked, which is what noise looks like and is not rounded away.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_ticks: Option<f64>,
    /// Milliseconds of the compositor's processor time for each frame: The
    /// run's ticks alone, and the net ticks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gross_ms_per_frame: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_ms_per_frame: Option<f64>,
    /// Why a figure is not given, when one is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_given: Option<String>,
}

/// The frames a capture delivered: The ready frames of a Wayland capture
/// protocol, or the buffers of a screen cast. The cursor's own session has
/// frames of its own, which are not the source's.
fn frames_delivered(records: &[Record]) -> u64 {
    let of_protocols: usize = super::frame_timing::PROTOCOLS
        .iter()
        .filter(|protocol| protocol.member_prefix.is_empty())
        .map(|protocol| super::frame_timing::summarize(records, protocol).frames_ready)
        .sum();
    (of_protocols + super::cast_timing::summarize(records).buffers) as u64
}

/// One window of the compositor's process between two readings, with the
/// pid and start time that say which process it was.
fn window_cost(
    from: (usize, &Record),
    to: (usize, &Record),
) -> Result<(WindowCost, ProcessSpent, u64), String> {
    let elapsed_ns =
        to.1.instrument_arrival_ns
            .saturating_sub(from.1.instrument_arrival_ns);
    let process = process_spent(from.1, to.1, None, elapsed_ns)?;
    let started = counter(from.1, &["compositor_process", "starttime_ticks"])?;
    Ok((
        WindowCost {
            from_record: from.0,
            to_record: to.0,
            elapsed_ns,
            ticks: process.user_ticks + process.system_ticks,
        },
        process,
        started,
    ))
}

/// What the compositor spent for each frame the capture took, against a quiet
/// window taken before it. Nothing for a capture with no quiet window, which
/// is every capture that was not asked for one.
pub(crate) fn per_frame(records: &[Record]) -> Option<FrameCost> {
    let reading = |when: &str, last: bool| {
        let mut found = records.iter().enumerate().filter(|(_, r)| {
            r.mechanism_id == MACHINE_MECHANISM
                && r.member == MACHINE_MEMBER
                && r.field("when").and_then(Native::as_str) == Some(when)
        });
        if last {
            found.next_back()
        } else {
            found.next()
        }
    };
    let reference = (
        reading(REFERENCE_START, false)?,
        reading(REFERENCE_END, true)?,
    );
    let frames = frames_delivered(records);
    let mut given = FrameCost {
        frames,
        run: None,
        reference: None,
        clock_ticks_per_second: None,
        process: None,
        net_ticks: None,
        gross_ms_per_frame: None,
        net_ms_per_frame: None,
        not_given: None,
    };
    let Some(run) = reading("start", false).zip(reading("end", true)) else {
        given.not_given =
            Some("the capture holds no reading of the run's start and end".to_owned());
        return Some(given);
    };
    let figures = (|| {
        let (quiet, quiet_process, quiet_started) = window_cost(reference.0, reference.1)?;
        let (ran, ran_process, ran_started) = window_cost(run.0, run.1)?;
        if (quiet_process.pid, quiet_started) != (ran_process.pid, ran_started) {
            return Err(format!(
                "the quiet window and the run are of two processes (pid {} started at tick {}, \
                 and pid {} started at tick {})",
                quiet_process.pid, quiet_started, ran_process.pid, ran_started
            ));
        }
        let rate = |record: &Record| {
            record
                .field("clock_ticks_per_second")
                .and_then(Native::as_u64)
        };
        let ticks_per_second = rate(reference.0.1)
            .filter(|first| rate(run.1.1) == Some(*first) && rate(run.0.1) == Some(*first))
            .filter(|rate| *rate > 0)
            .ok_or_else(|| {
                "the tick rate is not the same in every reading, so no seconds are given".to_owned()
            })?;
        if quiet.elapsed_ns == 0 || ran.elapsed_ns == 0 {
            return Err("a window of no length gives no rate".to_owned());
        }
        Ok((quiet, ran, ran_process, ticks_per_second))
    })();
    match figures {
        Err(why) => given.not_given = Some(why),
        Ok((quiet, ran, process, ticks_per_second)) => {
            let unasked_rate = quiet.ticks as f64 / quiet.elapsed_ns as f64;
            let net_ticks = ran.ticks as f64 - unasked_rate * ran.elapsed_ns as f64;
            let per_frame_ms = |ticks: f64| {
                (frames > 0).then(|| ticks / ticks_per_second as f64 * 1000.0 / frames as f64)
            };
            given.gross_ms_per_frame = per_frame_ms(ran.ticks as f64);
            given.net_ms_per_frame = per_frame_ms(net_ticks);
            if frames == 0 {
                given.not_given = Some("the run delivered no frame".to_owned());
            }
            given.net_ticks = Some(net_ticks);
            given.clock_ticks_per_second = Some(ticks_per_second);
            given.process = Some(NamedProcess {
                pid: process.pid,
                comm: process.comm,
            });
            given.run = Some(ran);
            given.reference = Some(quiet);
        }
    }
    Some(given)
}

impl FrameCost {
    /// The figures as lines for a person, with the records they rest on.
    pub(crate) fn to_text(&self) -> String {
        let mut out = String::new();
        let (Some(run), Some(quiet)) = (&self.run, &self.reference) else {
            let _ = writeln!(
                out,
                "The compositor's cost per captured frame: Not given: {}",
                self.not_given
                    .as_deref()
                    .unwrap_or("no reason was recorded")
            );
            return out;
        };
        let rests_on = format!(
            "[records {}, {}, {}, {}]",
            quiet.from_record, quiet.to_record, run.from_record, run.to_record
        );
        let ticks = |ticks: u64, elapsed_ns: u64| {
            format!("{ticks} ticks over {:.3} s", elapsed_ns as f64 / 1e9)
        };
        let _ = writeln!(
            out,
            "The compositor's cost per captured frame, {} frame(s) delivered:",
            self.frames
        );
        let _ = writeln!(
            out,
            "  Its process{} spent {} in the run, and {} in the quiet window before it, in which \
             nothing was capturing  {rests_on}",
            self.process
                .as_ref()
                .map_or_else(String::new, |process| format!(
                    " (pid {}, `{}`)",
                    process.pid,
                    process.comm.as_deref().unwrap_or("name not read")
                )),
            ticks(run.ticks, run.elapsed_ns),
            ticks(quiet.ticks, quiet.elapsed_ns),
        );
        match (self.net_ms_per_frame, self.gross_ms_per_frame) {
            (Some(net), Some(gross)) => {
                let _ = writeln!(
                    out,
                    "  {net:.3} ms for each frame beyond what it spends unasked ({} ticks net), \
                     {gross:.3} ms for each frame counting all of the run",
                    self.net_ticks
                        .map_or_else(|| "?".to_owned(), |net| format!("{net:.1}"))
                );
            }
            _ => {
                let _ = writeln!(
                    out,
                    "  No figure for each frame: {}",
                    self.not_given
                        .as_deref()
                        .unwrap_or("no reason was recorded")
                );
            }
        }
        out.push_str(
            "  A tick is a whole count (the tick rate gives its length), so a short run or a \
             short quiet window is coarse, and a net figure below zero is what the compositor \
             spends unasked varying, not a negative cost. No figure here is a verdict.\n",
        );
        out
    }
}

impl Spent {
    /// The same reading with its two records at other places: For a run
    /// whose records went to a file as it ran, where the place of a record
    /// is its line and not where it stood in memory.
    pub(crate) fn at_records(mut self, from: usize, to: usize) -> Self {
        self.from.record = from;
        self.to.record = to;
        self
    }

    /// The reading as lines for a person: What the process at the Wayland
    /// socket spent and what of the machine's time was steal, each with the
    /// two records it rests on, or why it is not given.
    pub(crate) fn to_text(&self) -> String {
        let mut out = String::new();
        let rests_on = format!("[records {}, {}]", self.from.record, self.to.record);
        let _ = writeln!(
            out,
            "Processor time, from the {} reading of the machine's state to the {} one ({:.3} s \
             apart, {} reading(s) in the capture):",
            if self.from.when.is_empty() {
                "first"
            } else {
                &self.from.when
            },
            if self.to.when.is_empty() {
                "last"
            } else {
                &self.to.when
            },
            self.elapsed_ns as f64 / 1e9,
            self.readings
        );
        self.process_lines(&mut out, &rests_on);
        match (&self.machine, &self.machine_not_given) {
            (Some(machine), _) => {
                let _ = writeln!(
                    out,
                    "  All processors: {} of {} ticks were steal{}; {} user, {} system, {} idle, \
                     {} waiting for I/O  {rests_on}",
                    machine.steal_ticks,
                    machine.total_ticks,
                    machine
                        .steal_share
                        .map_or_else(String::new, |share| format!(" ({:.2}%)", share * 100.0)),
                    machine.user_ticks,
                    machine.system_ticks,
                    machine.idle_ticks,
                    machine.iowait_ticks
                );
            }
            (None, Some(why)) => {
                let _ = writeln!(out, "  All processors: Not given: {why}  {rests_on}");
            }
            (None, None) => {}
        }
        out.push_str(match self.compositor_found_by.as_deref() {
            Some("connection_peer") => {
                "  The process was found as the holder of the server end of a connection of the \
                 instrument's own, through the kernel's socket diagnostics and /proc, never by a \
                 name. No figure here is a verdict.\n"
            }
            Some("listening_holder") => {
                "  The process was found as the holder of the listening Wayland socket, through \
                 /proc/net/unix and /proc, never by a name. No figure here is a verdict.\n"
            }
            _ => {
            "  The process is the one the kernel named for the socket, and the name is its own: \
             Where a wrapper made the socket, these are the wrapper's ticks. No figure here is a \
             verdict.\n"
            }
        });
        out
    }

    /// What the compositor's process spent, named by how it was found, and
    /// the socket's creator where it is another process.
    fn process_lines(&self, out: &mut String, rests_on: &str) {
        let found_by = self.compositor_found_by.as_deref();
        let reason = |why: Option<&String>| why.map_or_else(String::new, |why| format!(" ({why})"));
        match (&self.compositor_process, &self.compositor_process_not_given) {
            (Some(process), _) => {
                let rate = self.clock_ticks_per_second.map_or_else(
                    || {
                        "; the tick rate is not in both readings, so no seconds are given"
                            .to_owned()
                    },
                    |rate| format!(" at {rate} ticks a second"),
                );
                let converted = process
                    .seconds
                    .map(|seconds| {
                        format!(
                            ": {seconds:.3} s of processor time{}",
                            process.of_one_processor.map_or_else(String::new, |share| {
                                format!(", {share:.3} of one processor over that time")
                            })
                        )
                    })
                    .unwrap_or_default();
                let named = format!(
                    "pid {}, `{}`",
                    process.pid,
                    process.comm.as_deref().unwrap_or("name not read")
                );
                let who = match found_by {
                    Some("connection_peer") => format!(
                        "The compositor's process, which holds the server end of the instrument's \
                         Wayland connection ({named})"
                    ),
                    Some("listening_holder") => format!(
                        "The compositor's process, which holds the listening Wayland socket \
                         ({named}), taken since no holder of the connection's server end was{}",
                        reason(self.why_not_connection_peer.as_ref())
                    ),
                    Some("socket_creator") => format!(
                        "The process that made the Wayland socket, as SO_PEERCRED names it \
                         ({named}), taken since no holder of the connection's server end was{}{}",
                        reason(self.why_not_connection_peer.as_ref()),
                        self.why_not_listening_holder
                            .as_ref()
                            .map_or_else(String::new, |why| format!(
                                " and no holder of the listening socket was ({why})"
                            ))
                    ),
                    _ => format!("The process at the Wayland socket ({named})"),
                };
                let _ = writeln!(
                    out,
                    "  {who}: {} ticks in user mode and {} in system mode{rate}{converted}  \
                     {rests_on}",
                    process.user_ticks, process.system_ticks
                );
            }
            (None, Some(why)) => {
                let who = if found_by.is_some() {
                    "The compositor's process"
                } else {
                    "The process at the Wayland socket"
                };
                let _ = writeln!(out, "  {who}: Not given: {why}  {rests_on}");
            }
            (None, None) => {}
        }
        if let Some(creator) = &self.socket_creator {
            let _ = writeln!(
                out,
                "  The Wayland socket was made by another process, pid {} (`{}`), as SO_PEERCRED \
                 names it; its ticks are not read  {rests_on}",
                creator.pid,
                creator.comm.as_deref().unwrap_or("name not read")
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Kind;

    /// A reading as the instrument writes it: `counters` are the cpu line's
    /// user, system, idle and steal, and the process's utime and stime.
    fn reading(when: &str, arrival_ns: u64, counters: [u64; 6]) -> Record {
        let [user, system, idle, steal, utime, stime] = counters;
        let number = |name: &str, value: u64| (name.to_owned(), Native::U64(value));
        Record::observed_at(
            (MACHINE_MECHANISM, "machine.state"),
            MACHINE_MEMBER,
            Kind::Snapshot,
            Native::Map(vec![
                ("when".to_owned(), Native::Str(when.to_owned())),
                number("clock_ticks_per_second", 100),
                (
                    "cpu_ticks".to_owned(),
                    Native::Map(vec![
                        number("user", user),
                        number("nice", 0),
                        number("system", system),
                        number("idle", idle),
                        number("iowait", 0),
                        number("irq", 0),
                        number("softirq", 0),
                        number("steal", steal),
                        number("guest", 0),
                        number("guest_nice", 0),
                    ]),
                ),
                (
                    "compositor_process".to_owned(),
                    Native::Map(vec![
                        ("pid".to_owned(), Native::I32(1423)),
                        ("comm".to_owned(), Native::Str("cosmic-comp".to_owned())),
                        number("utime_ticks", utime),
                        number("stime_ticks", stime),
                        number("starttime_ticks", 4242),
                    ]),
                ),
            ]),
            arrival_ns,
        )
    }

    fn other(arrival_ns: u64) -> Record {
        Record::observed_at(
            ("ext-image-copy", "capture.ext_image_copy"),
            "ready",
            Kind::Event,
            Native::Map(vec![]),
            arrival_ns,
        )
    }

    fn set(record: &mut Record, path: &[&str], value: Native) {
        let mut at = &mut record.payload;
        for name in path {
            let Native::Map(fields) = at else {
                panic!("no map at {name}");
            };
            at = &mut fields.iter_mut().find(|(key, _)| key == name).unwrap().1;
        }
        *at = value;
    }

    fn twenty_seconds() -> Vec<Record> {
        vec![
            reading("start", 1_000_000_000, [1000, 300, 50_000, 70, 5000, 900]),
            other(2_000_000_000),
            reading("end", 21_000_000_000, [2900, 400, 63_988, 82, 6290, 1210]),
        ]
    }

    #[test]
    fn what_was_spent_is_the_last_reading_less_the_first_with_the_records_it_rests_on() {
        let spent = over_window(&twenty_seconds()).unwrap();
        assert_eq!((spent.from.record, spent.to.record), (0, 2));
        assert_eq!(
            (spent.from.when.as_str(), spent.to.when.as_str()),
            ("start", "end")
        );
        assert_eq!(spent.elapsed_ns, 20_000_000_000);
        assert_eq!(spent.readings, 2);
        assert_eq!(spent.clock_ticks_per_second, Some(100));

        let process = spent.compositor_process.as_ref().unwrap();
        assert_eq!(
            (process.pid, process.comm.as_deref()),
            (1423, Some("cosmic-comp"))
        );
        assert_eq!((process.user_ticks, process.system_ticks), (1290, 310));
        assert!((process.seconds.unwrap() - 16.0).abs() < 1e-9);
        assert!((process.of_one_processor.unwrap() - 0.8).abs() < 1e-9);

        let machine = spent.machine.as_ref().unwrap();
        assert_eq!(machine.steal_ticks, 12);
        assert_eq!(machine.total_ticks, 1900 + 100 + 13_988 + 12);
        assert!((machine.steal_share.unwrap() - 12.0 / 16_000.0).abs() < 1e-12);

        let said = spent.to_text();
        assert!(
            said.contains(
                "The process at the Wayland socket (pid 1423, `cosmic-comp`): 1290 ticks in user \
                 mode and 310 in system mode at 100 ticks a second: 16.000 s of processor time, \
                 0.800 of one processor over that time  [records 0, 2]"
            ),
            "{said}"
        );
        assert!(
            said.contains("All processors: 12 of 16000 ticks were steal (0.07%)"),
            "{said}"
        );
    }

    /// The readings of a build that looks up the holder of the connection's
    /// server end: `found_by` and its reason on the process, and the
    /// socket's creator beside it.
    fn found_as(found_by: &str, creator_pid: i32) -> Vec<Record> {
        let mut records = twenty_seconds();
        for at in [0, 2] {
            let Native::Map(fields) = &mut records[at].payload else {
                panic!("a reading is a map");
            };
            let (_, Native::Map(process)) = fields
                .iter_mut()
                .find(|(name, _)| name == "compositor_process")
                .unwrap()
            else {
                panic!("the process is a map");
            };
            process.insert(0, ("found_by".to_owned(), Native::Str(found_by.to_owned())));
            if found_by != "connection_peer" {
                process.insert(
                    1,
                    (
                        "why_not_connection_peer".to_owned(),
                        Native::Str("the kernel's unix_diag is not loaded".to_owned()),
                    ),
                );
            }
            if found_by == "socket_creator" {
                process.insert(
                    2,
                    (
                        "why_not_listening_holder".to_owned(),
                        Native::Str("/proc/net/unix has no listening socket".to_owned()),
                    ),
                );
            }
            fields.push((
                "socket_creator".to_owned(),
                Native::Map(vec![
                    ("pid".to_owned(), Native::I32(creator_pid)),
                    ("comm".to_owned(), Native::Str("kwin_wayland_wr".to_owned())),
                ]),
            ));
        }
        records
    }

    #[test]
    fn the_process_is_named_by_how_it_was_found_and_another_creator_beside_it() {
        let spent = over_window(&found_as("connection_peer", 1309)).unwrap();
        assert_eq!(
            spent.compositor_found_by.as_deref(),
            Some("connection_peer")
        );
        assert_eq!(
            spent.socket_creator,
            Some(NamedProcess {
                pid: 1309,
                comm: Some("kwin_wayland_wr".to_owned())
            })
        );
        let said = spent.to_text();
        assert!(
            said.contains(
                "The compositor's process, which holds the server end of the instrument's Wayland \
                 connection (pid 1423, `cosmic-comp`): 1290 ticks in user mode"
            ),
            "{said}"
        );
        assert!(
            said.contains(
                "The Wayland socket was made by another process, pid 1309 (`kwin_wayland_wr`)"
            ),
            "{said}"
        );
        assert!(said.contains("never by a name"), "{said}");

        // The holder made the socket itself: No second process is named.
        let same = over_window(&found_as("connection_peer", 1423)).unwrap();
        assert_eq!(same.socket_creator, None);
        assert!(!same.to_text().contains("made by another process"));

        // The creator was taken: The text says so and why, and names no
        // second process.
        let fallback = over_window(&found_as("socket_creator", 1423)).unwrap();
        assert_eq!(fallback.socket_creator, None);
        let said = fallback.to_text();
        assert!(
            said.contains(
                "The process that made the Wayland socket, as SO_PEERCRED names it (pid 1423, \
                 `cosmic-comp`), taken since no holder of the connection's server end was (the \
                 kernel's unix_diag is not loaded) and no holder of the listening socket was \
                 (/proc/net/unix has no listening socket)"
            ),
            "{said}"
        );
        assert!(said.contains("these are the wrapper's ticks"), "{said}");

        // The holder of the listening socket was taken: The text says so and
        // why the first lookup took none, and names the wrapper beside it.
        let listener = over_window(&found_as("listening_holder", 1309)).unwrap();
        assert_eq!(
            listener.compositor_found_by.as_deref(),
            Some("listening_holder")
        );
        assert_eq!(listener.socket_creator.map(|c| c.pid), Some(1309));
        assert_eq!(listener.why_not_listening_holder, None);
        let said = over_window(&found_as("listening_holder", 1309))
            .unwrap()
            .to_text();
        assert!(
            said.contains(
                "The compositor's process, which holds the listening Wayland socket (pid 1423, \
                 `cosmic-comp`), taken since no holder of the connection's server end was (the \
                 kernel's unix_diag is not loaded): 1290 ticks in user mode"
            ),
            "{said}"
        );
        assert!(
            said.contains("The Wayland socket was made by another process, pid 1309"),
            "{said}"
        );
        assert!(said.contains("through /proc/net/unix and /proc"), "{said}");

        // A process not given is the compositor's in a capture that says how
        // it was found.
        let mut records = found_as("connection_peer", 1309);
        set(
            &mut records[2],
            &["compositor_process", "starttime_ticks"],
            Native::U64(1),
        );
        let said = over_window(&records).unwrap().to_text();
        assert!(
            said.contains("The compositor's process: Not given"),
            "{said}"
        );
    }

    #[test]
    fn the_first_and_the_last_reading_are_taken_by_arrival_and_readings_between_are_counted() {
        // As a capture written whole holds them: The readings between
        // follow the dissector's records, and the end follows those.
        let mut records = twenty_seconds();
        records.insert(
            2,
            reading(
                "interval",
                11_000_000_000,
                [1900, 350, 57_000, 75, 5600, 1000],
            ),
        );
        let spent = over_window(&records).unwrap();
        assert_eq!(spent.readings, 3);
        assert_eq!((spent.from.record, spent.to.record), (0, 3));
        assert_eq!(spent.compositor_process.unwrap().user_ticks, 1290);

        // A run that was killed has no reading at its end, and the last
        // one it holds is then the end of what is given.
        records.pop();
        let cut = over_window(&records).unwrap();
        assert_eq!(cut.to.when, "interval");
        assert_eq!(cut.elapsed_ns, 10_000_000_000);
        assert_eq!(cut.compositor_process.unwrap().user_ticks, 600);
    }

    #[test]
    fn a_capture_without_the_counters_says_nothing_and_one_reading_gives_no_difference() {
        assert_eq!(over_window(&[other(1)]), None);
        // A record of a build before the counters has none of the members.
        let mut earlier = twenty_seconds();
        for record in &mut earlier {
            if let Native::Map(fields) = &mut record.payload {
                fields.retain(|(name, _)| name == "when");
            }
        }
        assert_eq!(over_window(&earlier), None);

        let one = over_window(&twenty_seconds()[..1]).unwrap();
        assert!(one.compositor_process.is_none() && one.machine.is_none());
        assert!(
            one.machine_not_given
                .as_deref()
                .unwrap()
                .contains("one reading")
        );
    }

    #[test]
    fn a_figure_is_refused_with_what_was_missing_and_the_other_is_still_given() {
        // No Wayland socket: The process was not read, and steal still is.
        let mut records = twenty_seconds();
        for at in [0, 2] {
            set(
                &mut records[at],
                &["compositor_process"],
                Native::not_read("no Wayland display: WAYLAND_DISPLAY is not set"),
            );
        }
        let spent = over_window(&records).unwrap();
        assert!(spent.compositor_process.is_none());
        let why = spent.compositor_process_not_given.as_deref().unwrap();
        assert!(why.contains("WAYLAND_DISPLAY is not set"), "{why}");
        assert_eq!(spent.machine.as_ref().unwrap().steal_ticks, 12);
        assert!(
            spent
                .to_text()
                .contains("The process at the Wayland socket: Not given")
        );

        // Another process at the end, by its start time.
        let mut records = twenty_seconds();
        set(
            &mut records[2],
            &["compositor_process", "starttime_ticks"],
            Native::U64(99_999),
        );
        let why = over_window(&records)
            .unwrap()
            .compositor_process_not_given
            .unwrap();
        assert!(why.contains("two processes"), "{why}");

        // A kernel line with no steal column, and a counter that fell.
        let mut records = twenty_seconds();
        set(
            &mut records[0],
            &["cpu_ticks", "steal"],
            Native::not_read("the cpu line of /proc/stat has no steal column"),
        );
        set(
            &mut records[2],
            &["compositor_process", "utime_ticks"],
            Native::U64(1),
        );
        let spent = over_window(&records).unwrap();
        assert!(
            spent
                .machine_not_given
                .as_deref()
                .unwrap()
                .contains("no steal column")
        );
        assert!(
            spent
                .compositor_process_not_given
                .as_deref()
                .unwrap()
                .contains("lower at the last reading")
        );

        // Two tick rates are no rate: The ticks are given, and no seconds.
        let mut records = twenty_seconds();
        set(
            &mut records[2],
            &["clock_ticks_per_second"],
            Native::U64(250),
        );
        let spent = over_window(&records).unwrap();
        assert_eq!(spent.clock_ticks_per_second, None);
        let process = spent.compositor_process.as_ref().unwrap();
        assert_eq!(process.user_ticks, 1290);
        assert_eq!(process.seconds, None);
        assert!(spent.to_text().contains("no seconds are given"));
    }

    /// A screen cast's six buffers, with the machine's state read twice in a
    /// quiet window of two seconds and twice around a run of five, as
    /// `capture observe --quiet-reference 2` writes them. The compositor's
    /// process spent 6 ticks (3 a second) in the quiet window and 40 in the
    /// run.
    fn with_a_quiet_window() -> Vec<Record> {
        let mut records = crate::capture::parse(
            include_str!("../../tests/fixtures/captures/gnome-screencast.json"),
            "fixture",
        )
        .unwrap()
        .records;
        let at = |seconds: u64| 1_000_000_000 * seconds;
        records.extend([
            reading(REFERENCE_START, at(1), [0, 0, 0, 0, 1000, 500]),
            reading(REFERENCE_END, at(3), [0, 0, 0, 0, 1004, 502]),
            reading("start", at(4), [0, 0, 0, 0, 1010, 505]),
            reading("end", at(9), [0, 0, 0, 0, 1040, 515]),
        ]);
        records
    }

    #[test]
    fn the_compositors_cost_per_frame_is_the_runs_ticks_less_the_quiet_windows_rate_over_each_frame()
     {
        let records = with_a_quiet_window();
        let given = per_frame(&records).unwrap();
        assert_eq!(given.frames, 6);
        assert_eq!(given.not_given, None);
        let (quiet, run) = (
            given.reference.as_ref().unwrap(),
            given.run.as_ref().unwrap(),
        );
        assert_eq!((quiet.ticks, quiet.elapsed_ns), (6, 2_000_000_000));
        assert_eq!((run.ticks, run.elapsed_ns), (40, 5_000_000_000));
        // 3 ticks a second unasked over 5 seconds is 15 ticks, so 25 are
        // the capture's: 0.25 s over 6 frames. All 40 are 0.4 s over 6.
        assert!((given.net_ticks.unwrap() - 25.0).abs() < 1e-9);
        assert!((given.net_ms_per_frame.unwrap() - 41.666_666).abs() < 1e-3);
        assert!((given.gross_ms_per_frame.unwrap() - 66.666_666).abs() < 1e-3);
        assert_eq!(given.process.as_ref().unwrap().pid, 1423);
        // The quiet window rests on its own records, the run on its own.
        assert_eq!(
            (
                quiet.to_record - quiet.from_record,
                run.to_record - run.from_record
            ),
            (1, 1)
        );
        let said = given.to_text();
        assert!(said.contains("6 frame(s) delivered"), "{said}");
        assert!(
            said.contains("41.667 ms for each frame beyond what it spends unasked"),
            "{said}"
        );
        assert!(
            said.contains("66.667 ms for each frame counting all of the run"),
            "{said}"
        );

        // The two readings of the quiet window are no part of the run.
        let spent = over_window(&records).unwrap();
        assert_eq!(spent.from.when, "start");
        assert_eq!(spent.to.when, "end");
        assert_eq!(spent.compositor_process.unwrap().user_ticks, 30);
    }

    #[test]
    fn a_capture_with_no_quiet_window_has_no_cost_per_frame() {
        let mut records = with_a_quiet_window();
        records.retain(|record| !is_reference(record));
        assert_eq!(per_frame(&records), None);
    }

    #[test]
    fn two_processes_or_no_frame_give_no_figure_and_say_why() {
        let mut records = with_a_quiet_window();
        let last = records.len() - 1;
        set(
            &mut records[last],
            &["compositor_process", "starttime_ticks"],
            Native::U64(9),
        );
        let first = records.len() - 2;
        set(
            &mut records[first],
            &["compositor_process", "starttime_ticks"],
            Native::U64(9),
        );
        let given = per_frame(&records).unwrap();
        assert!(
            given
                .not_given
                .as_deref()
                .unwrap()
                .contains("two processes")
        );
        assert_eq!(given.net_ms_per_frame, None);
        assert!(given.to_text().contains("Not given"));

        let mut none = with_a_quiet_window();
        none.retain(|record| record.mechanism_id == MACHINE_MECHANISM);
        let given = per_frame(&none).unwrap();
        assert_eq!(given.frames, 0);
        assert_eq!(given.gross_ms_per_frame, None);
        assert_eq!(given.net_ms_per_frame, None);
        assert_eq!(
            given.not_given.as_deref(),
            Some("the run delivered no frame")
        );
        // The ticks are still there to read.
        assert_eq!(given.run.unwrap().ticks, 40);
    }
}
