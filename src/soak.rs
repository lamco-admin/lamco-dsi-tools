//! A long run: The flags that ask for one, the plan of its stream, what it
//! records of the machine it ran on, and what it says when it ends.
//!
//! Most figures of the toolkit rest on a few hundred samples of an idle
//! machine. `--soak <duration>` on a command that records for a window makes
//! the run long and writes its capture as a stream while it goes
//! (`crate::capture_stream`), so that hours fit in bounded memory and a kill
//! keeps what was recorded. Such a run also records the machine's processor
//! count, load average and memory when it starts and when it ends, which
//! `dsido load` commands were running and which commands held an idle
//! inhibitor, so that the capture states what it was taken under.
//!
//! The same record holds what the machine and the compositor spent meanwhile,
//! as counters a reader subtracts: The first line of `/proc/stat`, with the
//! time stolen from a virtual machine, and the processor time of the
//! compositor's process (`Compositor`), from its `/proc/<pid>/stat`. Both
//! are in the kernel's clock ticks, with the tick rate beside them, and
//! nothing is converted or subtracted here. Every command that records for a
//! window writes the record at both ends, and with `--machine-every` between.

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use crate::capture::CaptureSink;
use crate::capture_stream::{Asked, Ended};
use crate::cli::RequestedWindow;
use crate::record::{Kind, Native, Record};
use crate::spill::{size_text, span_text};
use crate::timing;
use crate::transport::Fault;
use crate::transport::connection_peer::{self, Choice, Creator, Found, Held, Search};
use crate::transport::listening_socket::Listening;
use crate::transport::machine::{self, ProcTexts};
use crate::transport::wayland;

/// The mechanism the machine's state is recorded under. It is the
/// instrument's own reading of `/proc`, and is listed in a capture like a
/// dissector.
pub(crate) const MECHANISM: (&str, &str) = ("machine-state", "machine.state");

/// The member of the records: One at each end of a run, and one for each
/// reading between where an interval was asked for.
pub(crate) const MEMBER: &str = "machine_state";

/// How the process whose processor time is recorded was found, as the record
/// says it, where `SO_PEERCRED` named it. The number is the kernel's answer
/// about the socket and never a search for a process by its name.
const PROCESS_SOURCE: &str = "SO_PEERCRED of the Wayland socket, read once when the command \
                              started, then /proc/<pid>/stat at each reading";

/// The same, where the process holds the server end of the instrument's
/// connection.
const HOLDER_SOURCE: &str = "the process that holds the server end of the instrument's Wayland \
                             connection, found once when the command started through \
                             NETLINK_SOCK_DIAG and /proc/<pid>/fd, then /proc/<pid>/stat at each \
                             reading";

/// The same, where the process holds the listening socket.
const LISTENER_SOURCE: &str = "the process that holds the listening Wayland socket, found once when \
                               the command started through /proc/net/unix and /proc/<pid>/fd, \
                               then /proc/<pid>/stat at each reading";

/// How `listening_socket` was read.
const LISTENING_SOURCE: &str = "/proc/net/unix, the one listening line bound to the display's path, \
                                then /proc/<pid>/fd, read once when the command started";

/// How `socket_creator` was read.
const CREATOR_SOURCE: &str = "SO_PEERCRED of the instrument's Wayland connection, which names the \
                              process that set the display socket listening, read once when the \
                              command started";

/// How the process whose processor time is recorded was found. The three
/// lookups are taken in this order, and each later one says why the earlier
/// ones took no process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FoundBy {
    /// It holds the server end of the instrument's Wayland connection.
    ConnectionPeer,
    /// It holds the listening socket, since no holder of the server end was
    /// taken.
    ListeningHolder { why_not_connection_peer: String },
    /// `SO_PEERCRED` named it, since no holder of either socket was taken.
    SocketCreator {
        why_not_connection_peer: String,
        why_not_listening_holder: String,
    },
}

/// The compositor's process as a command found it, once, with what the
/// finding rests on as the records hold it. See
/// `transport::connection_peer` for the lookup and its rule.
#[derive(Debug, Clone)]
pub(crate) struct Compositor {
    /// The process taken and how, or why there is none.
    pub process: Result<(i32, FoundBy), Fault>,
    socket_creator: Native,
    connection_peer: Native,
    listening_socket: Native,
}

impl Compositor {
    /// Look the process up on the display the environment names.
    pub(crate) fn find() -> Self {
        Self::of(&wayland::compositor_by_connection())
    }

    /// The process the lookup's findings give: The holder of the server end
    /// where the rule takes one, else the holder of the listening socket
    /// where the rule takes one, and otherwise the process that made the
    /// socket, with why.
    pub(crate) fn of(found: &Result<Found, Fault>) -> Self {
        let found = match found {
            Ok(found) => found,
            Err(fault) => {
                return Self {
                    process: Err(fault.clone()),
                    socket_creator: not_read_because(fault),
                    connection_peer: not_read_because(fault),
                    listening_socket: not_read_because(fault),
                };
            }
        };
        let creator_pid = found.creator.as_ref().ok().map(|creator| creator.pid);
        let choice = found
            .peer
            .as_ref()
            .map(|search| connection_peer::choose(&search.peer, creator_pid));
        let listening_choice = found.listening.as_ref().map(|listening| {
            listening
                .held
                .as_ref()
                .map(|held| connection_peer::choose(held, creator_pid))
        });
        let not_peer = why_none_taken(&choice);
        let not_listening = match &listening_choice {
            Ok(choice) => why_none_taken(choice),
            Err(fault) => fault.message.clone(),
        };
        let process = match (&choice, &listening_choice, &found.creator) {
            (Ok(Choice::Taken { pid, .. }), _, _) => Ok((*pid, FoundBy::ConnectionPeer)),
            (_, Ok(Ok(Choice::Taken { pid, .. })), _) => Ok((
                *pid,
                FoundBy::ListeningHolder {
                    why_not_connection_peer: not_peer,
                },
            )),
            (_, _, Ok(creator)) => Ok((
                creator.pid,
                FoundBy::SocketCreator {
                    why_not_connection_peer: not_peer,
                    why_not_listening_holder: not_listening,
                },
            )),
            (_, _, Err(fault)) => Err(Fault {
                message: format!(
                    "{}, no holder of the connection's server end was taken ({not_peer}), and no \
                     holder of the listening socket was ({not_listening})",
                    fault.message
                ),
                ..fault.clone()
            }),
        };
        Self {
            process,
            socket_creator: creator_native(&found.creator),
            connection_peer: search_native(&found.peer, choice.as_ref().ok()),
            listening_socket: listening_native(
                &found.listening,
                listening_choice.as_ref().ok().and_then(|c| c.as_ref().ok()),
            ),
        }
    }

    fn found_by(&self) -> Option<&FoundBy> {
        self.process.as_ref().ok().map(|(_, by)| by)
    }
}

/// Why a lookup took no process, or nothing where it took one.
fn why_none_taken(choice: &Result<Choice, &Fault>) -> String {
    match choice {
        Ok(Choice::Taken { .. }) => String::new(),
        Ok(Choice::NoneTaken(why)) => why.clone(),
        Err(fault) => fault.message.clone(),
    }
}

fn creator_native(creator: &Result<Creator, Fault>) -> Native {
    match creator {
        Ok(creator) => Native::Map(vec![
            ("source".to_owned(), Native::Str(CREATOR_SOURCE.to_owned())),
            ("pid".to_owned(), Native::I32(creator.pid)),
            ("uid".to_owned(), Native::U32(creator.uid)),
            (
                "comm".to_owned(),
                creator
                    .comm
                    .as_ref()
                    .map_or_else(not_read_because, |comm| Native::Str(comm.clone())),
            ),
        ]),
        Err(fault) => not_read_because(fault),
    }
}

fn search_native(search: &Result<Search, Fault>, choice: Option<&Choice>) -> Native {
    let search = match search {
        Ok(search) => search,
        Err(fault) => return not_read_because(fault),
    };
    let mut fields = vec![
        ("client_inode".to_owned(), Native::U64(search.client_inode)),
        ("peer_inode".to_owned(), Native::U64(search.peer.inode)),
    ];
    fields.extend(held_fields(&search.peer, choice));
    Native::Map(fields)
}

/// The listening socket's lookup as a value: The path, what the lines of
/// `/proc/net/unix` said of it, and the holders of the one listening line's
/// socket with which was taken, or why none was looked for.
fn listening_native(listening: &Result<Listening, Fault>, choice: Option<&Choice>) -> Native {
    let listening = match listening {
        Ok(listening) => listening,
        Err(fault) => return not_read_because(fault),
    };
    let lines = &listening.lines;
    let mut fields = vec![
        (
            "source".to_owned(),
            Native::Str(LISTENING_SOURCE.to_owned()),
        ),
        ("path".to_owned(), Native::Str(listening.path.clone())),
        ("lines_read".to_owned(), Native::U64(lines.read)),
        ("lines_not_read".to_owned(), Native::U64(lines.not_read)),
        ("lines_with_path".to_owned(), Native::U64(lines.with_path)),
        (
            "listening_inodes".to_owned(),
            Native::List(lines.listening.iter().copied().map(Native::U64).collect()),
        ),
    ];
    match &listening.held {
        Ok(held) => {
            fields.push(("inode".to_owned(), Native::U64(held.inode)));
            fields.extend(held_fields(held, choice));
        }
        Err(fault) => {
            fields.push(("inode".to_owned(), not_read_because(fault)));
            fields.push(("taken".to_owned(), not_read_because(fault)));
        }
    }
    Native::Map(fields)
}

/// The holders of a socket, the counts of the search, and which holder was
/// taken and why, or why none was.
fn held_fields(held: &Held, choice: Option<&Choice>) -> Vec<(String, Native)> {
    let text_or_why = |value: &Result<String, String>| {
        value.as_ref().map_or_else(
            |why| Native::not_read(why.clone()),
            |text| Native::Str(text.clone()),
        )
    };
    let holders = held
        .holders
        .iter()
        .map(|holder| {
            Native::Map(vec![
                ("pid".to_owned(), Native::I32(holder.pid)),
                (
                    "ppid".to_owned(),
                    holder.ppid.as_ref().map_or_else(
                        |why| Native::not_read(why.clone()),
                        |ppid| Native::I32(*ppid),
                    ),
                ),
                ("comm".to_owned(), text_or_why(&holder.comm)),
            ])
        })
        .collect();
    let mut fields = vec![
        ("holders".to_owned(), Native::List(holders)),
        (
            "processes_searched".to_owned(),
            Native::U64(held.processes_searched),
        ),
        (
            "processes_not_readable".to_owned(),
            Native::U64(held.processes_not_readable),
        ),
    ];
    match choice {
        Some(Choice::Taken { pid, because }) => {
            fields.push(("taken".to_owned(), Native::I32(*pid)));
            fields.push(("taken_because".to_owned(), Native::Str(because.clone())));
        }
        Some(Choice::NoneTaken(why)) => {
            fields.push(("taken".to_owned(), Native::not_read(why.clone())));
        }
        None => {}
    }
    fields
}

/// A process and what its `/proc/<pid>/stat` read as.
#[derive(Debug, Clone)]
pub(crate) struct ProcessRead {
    pub pid: i32,
    pub stat: Result<String, Fault>,
}

/// The columns of the first line of `/proc/stat`, in the kernel's order and
/// by the names proc(5) gives them.
const CPU_COLUMNS: [&str; 10] = [
    "user",
    "nice",
    "system",
    "idle",
    "iowait",
    "irq",
    "softirq",
    "steal",
    "guest",
    "guest_nice",
];

/// The first line of `/proc/stat` as a value: The clock ticks all processors
/// together spent in each state since boot. A kernel that prints fewer
/// columns leaves the rest not read.
fn cpu_ticks(text: &str) -> Native {
    let Some(line) = text
        .lines()
        .find(|line| line.split_whitespace().next() == Some("cpu"))
    else {
        return Native::not_read("/proc/stat has no line that begins with cpu");
    };
    let mut columns = line.split_whitespace().skip(1);
    Native::Map(
        CPU_COLUMNS
            .iter()
            .map(|name| {
                let value = columns
                    .next()
                    .and_then(|column| column.parse::<u64>().ok())
                    .map_or_else(
                        || {
                            Native::not_read(format!(
                                "the cpu line of /proc/stat has no {name} column"
                            ))
                        },
                        Native::U64,
                    );
                ((*name).to_owned(), value)
            })
            .collect(),
    )
}

/// The compositor's process as a value: How it was found, its number, and
/// from its `/proc/<pid>/stat` the name, the processor time in user and in
/// system mode and the time it started, the three in clock ticks. The start
/// time is what tells a reader that two readings are of one process and not
/// of a number that was given out again.
fn process_ticks(process: &Result<ProcessRead, Fault>, found_by: Option<&FoundBy>) -> Native {
    let read = match process {
        Ok(read) => read,
        Err(fault) => return not_read_because(fault),
    };
    let mut fields = match found_by {
        Some(FoundBy::ConnectionPeer) => vec![
            ("source".to_owned(), Native::Str(HOLDER_SOURCE.to_owned())),
            (
                "found_by".to_owned(),
                Native::Str("connection_peer".to_owned()),
            ),
        ],
        Some(FoundBy::ListeningHolder {
            why_not_connection_peer,
        }) => vec![
            ("source".to_owned(), Native::Str(LISTENER_SOURCE.to_owned())),
            (
                "found_by".to_owned(),
                Native::Str("listening_holder".to_owned()),
            ),
            (
                "why_not_connection_peer".to_owned(),
                Native::Str(why_not_connection_peer.clone()),
            ),
        ],
        Some(FoundBy::SocketCreator {
            why_not_connection_peer,
            why_not_listening_holder,
        }) => vec![
            ("source".to_owned(), Native::Str(PROCESS_SOURCE.to_owned())),
            (
                "found_by".to_owned(),
                Native::Str("socket_creator".to_owned()),
            ),
            (
                "why_not_connection_peer".to_owned(),
                Native::Str(why_not_connection_peer.clone()),
            ),
            (
                "why_not_listening_holder".to_owned(),
                Native::Str(why_not_listening_holder.clone()),
            ),
        ],
        None => vec![("source".to_owned(), Native::Str(PROCESS_SOURCE.to_owned()))],
    };
    fields.push(("pid".to_owned(), Native::I32(read.pid)));
    // The name is in parentheses and may itself hold spaces and
    // parentheses, so the fields after it are counted from the last one.
    let parsed = read
        .stat
        .as_ref()
        .map_err(|fault| fault.message.clone())
        .and_then(|text| {
            let (before, after) = text
                .rsplit_once(')')
                .ok_or_else(|| "the stat file has no process name in parentheses".to_owned())?;
            let comm = before
                .split_once('(')
                .map(|(_, comm)| comm.to_owned())
                .ok_or_else(|| "the stat file has no process name in parentheses".to_owned())?;
            Ok((comm, after.split_whitespace().collect::<Vec<_>>()))
        });
    match parsed {
        Ok((comm, after)) => {
            // proc(5) numbers the fields from 1, and the first after the
            // name is the third.
            let field = |number: usize, name: &str| {
                after
                    .get(number - 3)
                    .and_then(|field| field.parse::<u64>().ok())
                    .map_or_else(
                        || {
                            Native::not_read(format!(
                                "the stat file has no field {number} ({name})"
                            ))
                        },
                        Native::U64,
                    )
            };
            fields.push(("comm".to_owned(), Native::Str(comm)));
            fields.push(("utime_ticks".to_owned(), field(14, "utime")));
            fields.push(("stime_ticks".to_owned(), field(15, "stime")));
            fields.push(("starttime_ticks".to_owned(), field(22, "starttime")));
        }
        Err(reason) => {
            for name in ["comm", "utime_ticks", "stime_ticks", "starttime_ticks"] {
                fields.push((name.to_owned(), Native::not_read(reason.clone())));
            }
        }
    }
    Native::Map(fields)
}

/// A size as a command line gives it: A number with `K`, `M` or `G` (powers
/// of 1024), or a bare number of bytes.
pub(crate) fn parse_size(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let (digits, unit) = match text.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((at, _)) => text.split_at(at),
        None => (text, ""),
    };
    let count: u64 = digits
        .parse()
        .map_err(|_| format!("`{text}` is not a size: Give it as 500M or 2G"))?;
    let factor: u64 = match unit {
        "" | "B" => 1,
        "K" | "KiB" => 1 << 10,
        "M" | "MiB" => 1 << 20,
        "G" | "GiB" => 1 << 30,
        _ => {
            return Err(format!(
                "`{text}` has the unit `{unit}`: The units are K, M and G, as powers of 1024"
            ));
        }
    };
    count
        .checked_mul(factor)
        .ok_or_else(|| format!("`{text}` is too large a size"))
}

/// The flags of a long run, for each command that can make one.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct SoakArgs {
    /// Record for this long (as 90s, 30m or 2h) in the place of --duration, and write the capture to --out as a stream while the run goes
    #[arg(long, value_name = "DURATION", value_parser = timing::parse_span)]
    pub soak: Option<Duration>,

    /// With --soak: End the run when its file reaches this size (as 500M or 4G; 0 for no cap)
    #[arg(long, value_name = "SIZE", default_value = "4G", value_parser = parse_size)]
    pub soak_cap: u64,

    /// With --soak: Say on standard error how far the run is, this often (0 for never)
    #[arg(long, value_name = "DURATION", default_value = "60s", value_parser = timing::parse_span)]
    pub soak_progress: Duration,
}

/// What a long run writes to, and how.
#[derive(Debug, Clone)]
pub(crate) struct StreamPlan {
    pub path: PathBuf,
    pub asked: Asked,
    pub duration: Duration,
    pub progress_every: Option<Duration>,
}

impl SoakArgs {
    /// The plan of the run's stream when `--soak` was given, and nothing
    /// when it was not. A line that asks for a long run and names no file
    /// is refused: A long run has nowhere else to put its records.
    pub(crate) fn plan(
        &self,
        sink: &CaptureSink,
        command: &str,
    ) -> Result<Option<StreamPlan>, Fault> {
        let Some(duration) = self.soak else {
            return Ok(None);
        };
        let Some(path) = &sink.out else {
            return Err(Fault::failed(
                "--soak writes the capture to a file while the run goes, and no file was named: \
                 Give --out <file>",
            ));
        };
        if duration.is_zero() {
            return Err(Fault::failed("--soak 0 asks for a run of no length"));
        }
        Ok(Some(StreamPlan {
            path: path.clone(),
            asked: Asked {
                command: command.to_owned(),
                duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
                size_cap_bytes: self.soak_cap,
            },
            duration,
            // In JSON mode standard error stays quiet, as for every notice.
            progress_every: (!self.soak_progress.is_zero() && !sink.json)
                .then_some(self.soak_progress),
        }))
    }
}

/// What a long run came to, which is what its command prints: The records
/// are in the file, and are not in memory to be summarized.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StreamReport {
    pub file: String,
    pub ended: Ended,
    pub records_written: u64,
    pub bytes_written: u64,
    pub size_cap_bytes: u64,
    pub asked_ms: u64,
    pub ran_ns: Option<u64>,
    /// How many records of each member were written.
    pub by_member: Vec<(String, u64)>,
    /// Why the file could not be written to its end, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_error: Option<String>,
    /// What the machine and the compositor's process spent from
    /// the reading at the start of the run to the one at its end, with the
    /// two records of the file it rests on. Absent for a run whose file
    /// does not hold both.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<crate::lens::machine_cost::Spent>,
}

/// The document a long run prints in JSON mode.
#[derive(Debug, Serialize)]
pub(crate) struct StreamDocument<'a> {
    pub soak: &'a StreamReport,
}

impl StreamReport {
    pub(crate) fn to_text(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Soak: Ran {} of the {} asked for, and ended because {}.",
            self.ran_ns
                .map_or_else(|| "an unknown time".to_owned(), span_text),
            span_text(self.asked_ms.saturating_mul(1_000_000)),
            self.ended.label()
        );
        let _ = writeln!(
            out,
            "Capture stream: {} ({} records, {}{})",
            self.file,
            self.records_written,
            size_text(self.bytes_written),
            if self.size_cap_bytes == 0 {
                ", no size cap".to_owned()
            } else {
                format!(", size cap {}", size_text(self.size_cap_bytes))
            }
        );
        if self.ended == Ended::SizeCap {
            let _ = writeln!(
                out,
                "The run ended early: The file reached its size cap. A longer run needs a larger \
                 --soak-cap, or 0 for none."
            );
        }
        if let Some(error) = &self.write_error {
            let _ = writeln!(
                out,
                "The run ended early: The file could no longer be written ({error}). It holds \
                 what was written until then."
            );
        }
        out.push_str("By member:\n");
        for (member, count) in &self.by_member {
            let _ = writeln!(out, "  {member:<24} {count}");
        }
        if let Some(machine) = &self.machine {
            out.push_str(&machine.to_text());
        }
        let _ = writeln!(
            out,
            "The records are in the file and were not kept in memory. Read it with `dsitell \
             timing {0}`, `dsitell timing {0} --series <figure> --bucket 1m` and `dsitell health \
             {0}`.",
            self.file
        );
        out
    }
}

/// The first number of a `/proc/meminfo` line, which is in kilobytes.
fn meminfo_kb(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
}

fn not_read_because(fault: &Fault) -> Native {
    Native::not_read(fault.message.clone())
}

/// `/proc/loadavg` as a value: The three averages, and the runnable and
/// existing scheduling entities of its fourth field.
fn load_average(text: &str) -> Native {
    let mut fields = text.split_whitespace();
    let mut average = || fields.next().and_then(|field| field.parse::<f64>().ok());
    let (Some(one), Some(five), Some(fifteen)) = (average(), average(), average()) else {
        return Native::not_read("/proc/loadavg did not begin with three numbers");
    };
    let mut entities = fields
        .next()
        .unwrap_or("")
        .split('/')
        .map(|n| n.parse::<u64>().ok());
    let count = |value: Option<Option<u64>>| {
        value.flatten().map_or_else(
            || Native::not_read("the fourth field of /proc/loadavg is not two numbers"),
            Native::U64,
        )
    };
    Native::Map(vec![
        ("one_minute".to_owned(), Native::F64(one)),
        ("five_minutes".to_owned(), Native::F64(five)),
        ("fifteen_minutes".to_owned(), Native::F64(fifteen)),
        ("runnable".to_owned(), count(entities.next())),
        ("entities".to_owned(), count(entities.next())),
    ])
}

fn memory(text: &str) -> Native {
    let kb = |key: &str| {
        meminfo_kb(text, key).map_or_else(
            || Native::not_read(format!("/proc/meminfo has no {key} line")),
            Native::U64,
        )
    };
    Native::Map(vec![
        ("total_kb".to_owned(), kb("MemTotal")),
        ("available_kb".to_owned(), kb("MemAvailable")),
        ("free_kb".to_owned(), kb("MemFree")),
        ("swap_free_kb".to_owned(), kb("SwapFree")),
    ])
}

/// The notes of running commands, each as JSON text, as a list of values.
fn notes_native(notes: &Result<Vec<String>, Fault>) -> Native {
    match notes {
        Ok(notes) => Native::List(
            notes
                .iter()
                .filter_map(|note| serde_json::from_str::<serde_json::Value>(note).ok())
                .map(|note| Native::from_json(&note))
                .collect(),
        ),
        Err(fault) => not_read_because(fault),
    }
}

/// The machine's state as one record. `when` is `start`, `end` or
/// `interval`. `loads` is the note of each `dsido load` command that was
/// running, as JSON text, and `inhibitors` that of each command that held an
/// idle inhibitor. `compositor` is how the compositor's process was found,
/// and `process` that process's stat file, or why there is none to read.
pub(crate) fn machine_state_record(
    when: &str,
    proc: &ProcTexts,
    loads: &Result<Vec<String>, Fault>,
    inhibitors: &Result<Vec<String>, Fault>,
    (compositor, process): (&Compositor, &Result<ProcessRead, Fault>),
    arrival_ns: u64,
) -> Record {
    let processors = match &proc.cpuinfo {
        Ok(text) => Native::U64(
            text.lines()
                .filter(|line| line.starts_with("processor"))
                .count() as u64,
        ),
        Err(fault) => not_read_because(fault),
    };
    Record::observed_at(
        MECHANISM,
        MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("when".to_owned(), Native::Str(when.to_owned())),
            ("processors".to_owned(), processors),
            (
                "processors_available".to_owned(),
                proc.available_parallelism.map_or_else(
                    || Native::not_read("the number of processors this process may use"),
                    Native::U64,
                ),
            ),
            (
                "load_average".to_owned(),
                proc.loadavg
                    .as_ref()
                    .map_or_else(not_read_because, |text| load_average(text)),
            ),
            (
                "memory".to_owned(),
                proc.meminfo
                    .as_ref()
                    .map_or_else(not_read_because, |text| memory(text)),
            ),
            ("loads_running".to_owned(), notes_native(loads)),
            ("inhibitors_running".to_owned(), notes_native(inhibitors)),
            (
                "clock_ticks_per_second".to_owned(),
                Native::U64(proc.clock_ticks_per_second),
            ),
            (
                "cpu_ticks".to_owned(),
                proc.stat
                    .as_ref()
                    .map_or_else(not_read_because, |text| cpu_ticks(text)),
            ),
            (
                "compositor_process".to_owned(),
                process_ticks(process, compositor.found_by()),
            ),
            (
                "socket_creator".to_owned(),
                compositor.socket_creator.clone(),
            ),
            (
                "connection_peer".to_owned(),
                compositor.connection_peer.clone(),
            ),
            (
                "listening_socket".to_owned(),
                compositor.listening_socket.clone(),
            ),
        ]),
        arrival_ns,
    )
}

/// The readings of the machine's state between the two ends of a run, for a
/// command that was asked for them at an interval. It is polled on the
/// command's own task beside the dissector, as the watch of the session is,
/// so a reading is taken when that task next runs after its time has come,
/// and its arrival time says when that was.
pub(crate) struct MachineBetween {
    every: Duration,
    compositor: Compositor,
    records: Vec<Record>,
}

impl MachineBetween {
    pub(crate) fn every(every: Duration, compositor: Compositor) -> Self {
        Self {
            every,
            compositor,
            records: Vec::new(),
        }
    }

    /// Read the machine's state at each interval for as long as this is
    /// polled, which is as long as the dissector beside it runs. Each record
    /// is handed over as it is made, so that a long run writes it where it
    /// happened. A reading that came late is not made up for by a burst.
    pub(crate) async fn follow(&mut self, window: &RequestedWindow) -> std::convert::Infallible {
        let mut due =
            tokio::time::interval_at(tokio::time::Instant::now() + self.every, self.every);
        due.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            due.tick().await;
            self.records
                .push(machine_state_now("interval", &self.compositor));
            window.spill(&mut self.records);
        }
    }

    /// The readings that were not handed over.
    pub(crate) fn end(self) -> Vec<Record> {
        self.records
    }
}

/// The machine's state, read now. `compositor` is the compositor's process
/// as it was found when the command started, or why it could not be.
pub(crate) fn machine_state_now(when: &str, compositor: &Compositor) -> Record {
    let process = compositor
        .process
        .as_ref()
        .map_err(Clone::clone)
        .map(|(pid, _)| ProcessRead {
            pid: *pid,
            stat: machine::read_process_stat(*pid),
        });
    machine_state_record(
        when,
        &machine::read_proc(),
        &machine::loads_announced(),
        &machine::inhibitors_announced(),
        (compositor, &process),
        timing::monotonic_now_ns(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::listening_socket::Lines;

    #[test]
    fn a_size_is_read_in_powers_of_1024() {
        assert_eq!(parse_size("0").unwrap(), 0);
        assert_eq!(parse_size("4096").unwrap(), 4096);
        assert_eq!(parse_size("500M").unwrap(), 500 << 20);
        assert_eq!(parse_size("2G").unwrap(), 2 << 30);
        assert_eq!(parse_size("64K").unwrap(), 64 << 10);
        assert!(parse_size("2T").unwrap_err().contains("K, M and G"));
        assert!(parse_size("99999999999999999999G").is_err());
    }

    fn sink(out: Option<&str>, json: bool) -> CaptureSink {
        CaptureSink {
            json,
            out: out.map(PathBuf::from),
            shareable: false,
        }
    }

    fn asked(soak: Option<u64>) -> SoakArgs {
        SoakArgs {
            soak: soak.map(Duration::from_secs),
            soak_cap: 1 << 20,
            soak_progress: Duration::from_secs(60),
        }
    }

    #[test]
    fn a_long_run_needs_a_file_and_no_flag_means_no_long_run() {
        assert!(
            asked(None)
                .plan(&sink(None, false), "capture observe")
                .unwrap()
                .is_none()
        );
        let refused = asked(Some(600))
            .plan(&sink(None, false), "capture observe")
            .unwrap_err();
        assert!(refused.message.contains("--out <file>"), "{refused}");

        let plan = asked(Some(600))
            .plan(&sink(Some("soak.jsonl"), false), "capture observe")
            .unwrap()
            .unwrap();
        assert_eq!(plan.asked.duration_ms, 600_000);
        assert_eq!(plan.asked.size_cap_bytes, 1 << 20);
        assert_eq!(plan.asked.command, "capture observe");
        assert_eq!(plan.progress_every, Some(Duration::from_secs(60)));

        // With --json nothing is said on standard error while it runs.
        let quiet = asked(Some(600))
            .plan(&sink(Some("soak.jsonl"), true), "capture observe")
            .unwrap()
            .unwrap();
        assert_eq!(quiet.progress_every, None);
    }

    fn texts() -> ProcTexts {
        ProcTexts {
            loadavg: Ok("4.02 2.50 1.10 5/1234 99887\n".to_owned()),
            meminfo: Ok("MemTotal:       32000000 kB\nMemFree:         1000000 kB\n\
                         MemAvailable:   20000000 kB\nSwapFree:        2000000 kB\n"
                .to_owned()),
            cpuinfo: Ok("processor\t: 0\nmodel name\t: x\n\nprocessor\t: 1\n".to_owned()),
            stat: Ok(
                "cpu  1000 20 300 50000 40 5 6 77 8 9\ncpu0 500 10 150 25000 20 2 3 40 4 4\n\
                      intr 12345\n"
                    .to_owned(),
            ),
            clock_ticks_per_second: 100,
            available_parallelism: Some(2),
        }
    }

    /// A stat file as the kernel writes it, with a name that holds a space
    /// and a parenthesis: Fields 14, 15 and 22 are 1290, 310 and 4242.
    fn stat_of(pid: i32) -> ProcessRead {
        ProcessRead {
            pid,
            stat: Ok(format!(
                "{pid} (cosmic (comp) S 1 {pid} {pid} 0 -1 4194560 900 0 3 0 1290 310 0 0 20 0 31 0 \
                 4242 1000000 69000 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0\n"
            )),
        }
    }

    fn held(inode: u64, holders: Vec<connection_peer::Holder>) -> Held {
        Held {
            inode,
            holders,
            processes_searched: 412,
            processes_not_readable: 160,
        }
    }

    fn search_of(holders: Vec<connection_peer::Holder>) -> Search {
        Search {
            client_inode: 88_001,
            peer: held(88_002, holders),
        }
    }

    const DISPLAY: &str = "/run/user/1000/wayland-0";

    /// The listening socket's lookup, with one listening line.
    fn listening_of(holders: Vec<connection_peer::Holder>) -> Listening {
        Listening {
            path: DISPLAY.to_owned(),
            lines: Lines {
                read: 815,
                not_read: 0,
                with_path: 3,
                listening: vec![41_203],
            },
            held: Ok(held(41_203, holders)),
        }
    }

    fn unix_diag_unloaded() -> Fault {
        Fault::not_available(
            "the kernel's unix_diag is not in /proc/modules nor in modules.builtin, and a request \
             for a Unix socket would have the kernel load it",
        )
    }

    fn holder(pid: i32, parent: i32, comm: &str) -> connection_peer::Holder {
        connection_peer::Holder {
            pid,
            ppid: Ok(parent),
            comm: Ok(comm.to_owned()),
        }
    }

    fn creator(pid: i32, comm: &str) -> Creator {
        Creator {
            pid,
            uid: 1000,
            comm: Ok(comm.to_owned()),
        }
    }

    /// A process found as the one holder of the connection's server end.
    fn by_holder(pid: i32) -> Compositor {
        Compositor::of(&Ok(Found {
            creator: Ok(creator(pid, "cosmic-comp")),
            peer: Ok(search_of(vec![holder(pid, 1, "cosmic-comp")])),
            listening: Ok(listening_of(vec![holder(pid, 1, "cosmic-comp")])),
        }))
    }

    fn no_display() -> Compositor {
        Compositor::of(&Err(Fault::not_available(
            "no Wayland display: WAYLAND_DISPLAY is not set",
        )))
    }

    #[test]
    fn the_holder_of_the_server_end_is_taken_and_the_sockets_creator_is_kept_beside_it() {
        // KWin: The wrapper made the socket, the compositor holds the end.
        let kwin = Compositor::of(&Ok(Found {
            creator: Ok(creator(1309, "kwin_wayland_wr")),
            peer: Ok(search_of(vec![holder(1317, 1309, "kwin_wayland")])),
            listening: Ok(listening_of(vec![
                holder(1309, 1000, "kwin_wayland_wr"),
                holder(1317, 1309, "kwin_wayland"),
            ])),
        }));
        assert_eq!(kwin.process, Ok((1317, FoundBy::ConnectionPeer)));
        let none = Ok(Vec::new());
        let record = machine_state_record(
            "start",
            &texts(),
            &none,
            &none,
            (&kwin, &Ok(stat_of(1317))),
            9,
        );
        let at = |path: &[&str]| record.payload.at(path);
        assert!(matches!(
            at(&["compositor_process", "pid"]),
            Some(Native::I32(1317))
        ));
        assert!(matches!(
            at(&["socket_creator", "pid"]),
            Some(Native::I32(1309))
        ));
        assert_eq!(
            at(&["socket_creator", "comm"]).and_then(Native::as_str),
            Some("kwin_wayland_wr")
        );
        assert!(matches!(
            at(&["socket_creator", "uid"]),
            Some(Native::U32(1000))
        ));
        assert!(matches!(
            at(&["connection_peer", "taken"]),
            Some(Native::I32(1317))
        ));
        assert_eq!(
            at(&["connection_peer", "peer_inode"]).and_then(Native::as_u64),
            Some(88_002)
        );
        assert_eq!(
            at(&["connection_peer", "processes_not_readable"]).and_then(Native::as_u64),
            Some(160)
        );
        let Some(Native::List(holders)) = at(&["connection_peer", "holders"]) else {
            panic!("the holders are a list");
        };
        assert_eq!(holders.len(), 1);
        assert!(
            at(&["connection_peer", "taken_because"])
                .and_then(Native::as_str)
                .is_some_and(|why| why.contains("the one process"))
        );
    }

    #[test]
    fn where_no_holder_is_taken_the_sockets_creator_is_and_the_record_says_why() {
        // The lookup was not made.
        let unloaded = Compositor::of(&Ok(Found {
            creator: Ok(creator(1309, "kwin_wayland_wr")),
            peer: Err(unix_diag_unloaded()),
            listening: Err(Fault::refused("/proc/net/unix may not be read: x")),
        }));
        let Ok((
            1309,
            FoundBy::SocketCreator {
                why_not_connection_peer: why,
                why_not_listening_holder: why_listening,
            },
        )) = &unloaded.process
        else {
            panic!("the creator is taken: {:?}", unloaded.process);
        };
        assert!(why.contains("unix_diag"), "{why}");
        assert!(why_listening.contains("/proc/net/unix"), "{why_listening}");
        let none = Ok(Vec::new());
        let record = machine_state_record(
            "start",
            &texts(),
            &none,
            &none,
            (&unloaded, &Ok(stat_of(1309))),
            9,
        );
        let at = |path: &[&str]| record.payload.at(path);
        assert_eq!(
            at(&["compositor_process", "found_by"]).and_then(Native::as_str),
            Some("socket_creator")
        );
        assert!(
            at(&["compositor_process", "why_not_connection_peer"])
                .and_then(Native::as_str)
                .is_some_and(|why| why.contains("unix_diag"))
        );
        assert!(
            at(&["compositor_process", "why_not_listening_holder"])
                .and_then(Native::as_str)
                .is_some_and(|why| why.contains("may not be read"))
        );
        assert!(
            record
                .field("listening_socket")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("may not be read"))
        );
        assert!(
            at(&["compositor_process", "source"])
                .and_then(Native::as_str)
                .is_some_and(|source| source.starts_with("SO_PEERCRED of the Wayland socket"))
        );
        assert!(
            record
                .field("connection_peer")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("unix_diag"))
        );

        // The lookup was made and the rule took no holder: Every holder is
        // still recorded, and the creator is taken.
        let strangers = Compositor::of(&Ok(Found {
            creator: Ok(creator(1309, "a")),
            peer: Ok(search_of(vec![holder(1309, 1, "a"), holder(1400, 1, "b")])),
            listening: Ok(listening_of(vec![
                holder(1309, 1, "a"),
                holder(1400, 1, "b"),
            ])),
        }));
        let Ok((
            1309,
            FoundBy::SocketCreator {
                why_not_connection_peer: why,
                ..
            },
        )) = &strangers.process
        else {
            panic!("the creator is taken: {:?}", strangers.process);
        };
        assert!(why.contains("whose parent is 1"), "{why}");
        let Native::Map(fields) = &strangers.connection_peer else {
            panic!("the search is recorded");
        };
        let taken = &fields.iter().find(|(name, _)| name == "taken").unwrap().1;
        assert!(taken.why_not_read().is_some());

        // Neither: The process is not read, with both reasons.
        let neither = Compositor::of(&Ok(Found {
            creator: Err(Fault::failed(
                "reading SO_PEERCRED of the Wayland connection: x",
            )),
            peer: Err(Fault::not_available("no unix_diag")),
            listening: Err(Fault::not_available("no line")),
        }));
        let fault = neither.process.unwrap_err();
        assert!(
            fault.message.contains("SO_PEERCRED")
                && fault.message.contains("no unix_diag")
                && fault.message.contains("no line")
        );

        // No display: Every member is not read with the transport's reason.
        let nothing = no_display();
        assert!(nothing.process.is_err());
        assert!(nothing.socket_creator.why_not_read().is_some());
        assert!(nothing.connection_peer.why_not_read().is_some());
        assert!(nothing.listening_socket.why_not_read().is_some());
    }

    #[test]
    fn where_unix_diag_is_not_loaded_the_holder_of_the_listening_socket_is_taken() {
        // KWin on a kernel that builds unix_diag as a module: The wrapper made
        // the socket and keeps it, and kwin_wayland, its child, holds it too.
        let kwin = Compositor::of(&Ok(Found {
            creator: Ok(creator(1305, "kwin_wayland_wr")),
            peer: Err(unix_diag_unloaded()),
            listening: Ok(listening_of(vec![
                holder(1305, 1000, "kwin_wayland_wr"),
                holder(1317, 1305, "kwin_wayland"),
            ])),
        }));
        let Ok((
            1317,
            FoundBy::ListeningHolder {
                why_not_connection_peer,
            },
        )) = &kwin.process
        else {
            panic!("the child is taken: {:?}", kwin.process);
        };
        assert!(why_not_connection_peer.contains("unix_diag"));
        let none = Ok(Vec::new());
        let record = machine_state_record(
            "start",
            &texts(),
            &none,
            &none,
            (&kwin, &Ok(stat_of(1317))),
            9,
        );
        let at = |path: &[&str]| record.payload.at(path);
        assert_eq!(
            at(&["compositor_process", "found_by"]).and_then(Native::as_str),
            Some("listening_holder")
        );
        assert!(
            at(&["compositor_process", "source"])
                .and_then(Native::as_str)
                .is_some_and(|source| source.contains("/proc/net/unix"))
        );
        assert!(
            at(&["compositor_process", "why_not_connection_peer"])
                .and_then(Native::as_str)
                .is_some_and(|why| why.contains("unix_diag"))
        );
        assert!(at(&["compositor_process", "why_not_listening_holder"]).is_none());
        assert_eq!(
            at(&["listening_socket", "path"]).and_then(Native::as_str),
            Some(DISPLAY)
        );
        assert_eq!(
            at(&["listening_socket", "inode"]).and_then(Native::as_u64),
            Some(41_203)
        );
        assert_eq!(
            at(&["listening_socket", "lines_with_path"]).and_then(Native::as_u64),
            Some(3)
        );
        assert!(matches!(
            at(&["listening_socket", "taken"]),
            Some(Native::I32(1317))
        ));
        assert!(
            at(&["listening_socket", "taken_because"])
                .and_then(Native::as_str)
                .is_some_and(|why| why.contains("a child of it"))
        );
        let Some(Native::List(holders)) = at(&["listening_socket", "holders"]) else {
            panic!("the holders are a list");
        };
        assert_eq!(holders.len(), 2);
        assert!(
            record
                .field("connection_peer")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn the_three_lookups_are_taken_in_their_order() {
        let pair = || {
            vec![
                holder(1305, 1000, "kwin_wayland_wr"),
                holder(1317, 1305, "kwin_wayland"),
            ]
        };
        // The connection's server end decides where it takes a process, and
        // the listening socket is recorded beside it.
        let both = Compositor::of(&Ok(Found {
            creator: Ok(creator(1305, "kwin_wayland_wr")),
            peer: Ok(search_of(vec![holder(1317, 1305, "kwin_wayland")])),
            listening: Ok(listening_of(vec![holder(1400, 1, "other")])),
        }));
        assert_eq!(both.process, Ok((1317, FoundBy::ConnectionPeer)));
        let Native::Map(fields) = &both.listening_socket else {
            panic!("the listening socket is recorded");
        };
        assert!(fields.iter().any(|(name, _)| name == "taken"));

        // The server end takes none: The listening socket's holder.
        let peer_none = Compositor::of(&Ok(Found {
            creator: Ok(creator(1305, "kwin_wayland_wr")),
            peer: Ok(search_of(Vec::new())),
            listening: Ok(listening_of(pair())),
        }));
        assert!(matches!(
            &peer_none.process,
            Ok((1317, FoundBy::ListeningHolder { why_not_connection_peer }))
                if why_not_connection_peer.contains("no process")
        ));

        // Neither takes one: The socket's creator, with both reasons. Two
        // listening lines give no inode and no holder is looked for.
        let two_lines = Ok(Listening {
            path: DISPLAY.to_owned(),
            lines: Lines {
                read: 815,
                not_read: 0,
                with_path: 2,
                listening: vec![41_203, 41_301],
            },
            held: Err(Fault::not_available(
                "/proc/net/unix lists 2 listening sockets bound to /run/user/1000/wayland-0, and \
                 one only is taken",
            )),
        });
        let creator_only = Compositor::of(&Ok(Found {
            creator: Ok(creator(1305, "kwin_wayland_wr")),
            peer: Err(unix_diag_unloaded()),
            listening: two_lines,
        }));
        let Ok((
            1305,
            FoundBy::SocketCreator {
                why_not_connection_peer,
                why_not_listening_holder,
            },
        )) = &creator_only.process
        else {
            panic!("the creator is taken: {:?}", creator_only.process);
        };
        assert!(why_not_connection_peer.contains("unix_diag"));
        assert!(why_not_listening_holder.contains("lists 2 listening sockets"));
        let Native::Map(fields) = &creator_only.listening_socket else {
            panic!("the lines are recorded");
        };
        let member = |name: &str| &fields.iter().find(|(n, _)| n == name).unwrap().1;
        assert!(matches!(member("listening_inodes"), Native::List(inodes) if inodes.len() == 2));
        assert!(member("inode").why_not_read().is_some());
        assert!(member("taken").why_not_read().is_some());
        assert!(!fields.iter().any(|(name, _)| name == "holders"));

        // Three holders of the listening socket are too many for the rule.
        let three = Compositor::of(&Ok(Found {
            creator: Ok(creator(1305, "kwin_wayland_wr")),
            peer: Err(unix_diag_unloaded()),
            listening: Ok(listening_of(vec![
                holder(1305, 1000, "a"),
                holder(1317, 1305, "b"),
                holder(1318, 1305, "c"),
            ])),
        }));
        assert!(matches!(
            &three.process,
            Ok((1305, FoundBy::SocketCreator { why_not_listening_holder, .. }))
                if why_not_listening_holder.starts_with("3 processes")
        ));
    }

    fn nobody() -> Result<ProcessRead, Fault> {
        Err(Fault::not_available(
            "no Wayland display: WAYLAND_DISPLAY is not set",
        ))
    }

    #[test]
    fn the_processor_times_are_the_kernels_counters_in_ticks_with_the_tick_rate() {
        let none = Ok(Vec::new());
        let record = machine_state_record(
            "start",
            &texts(),
            &none,
            &none,
            (&by_holder(1423), &Ok(stat_of(1423))),
            9,
        );
        assert_eq!(
            record
                .field("clock_ticks_per_second")
                .and_then(Native::as_u64),
            Some(100)
        );
        let cpu = |column: &str| {
            record
                .payload
                .at(&["cpu_ticks", column])
                .and_then(Native::as_u64)
        };
        assert_eq!(cpu("user"), Some(1000));
        assert_eq!(cpu("idle"), Some(50000));
        assert_eq!(cpu("steal"), Some(77));
        assert_eq!(cpu("guest_nice"), Some(9));

        let process = |member: &str| record.payload.at(&["compositor_process", member]);
        assert!(matches!(process("pid"), Some(Native::I32(1423))));
        assert_eq!(
            process("comm").and_then(Native::as_str),
            Some("cosmic (comp")
        );
        assert_eq!(process("utime_ticks").and_then(Native::as_u64), Some(1290));
        assert_eq!(process("stime_ticks").and_then(Native::as_u64), Some(310));
        assert_eq!(
            process("starttime_ticks").and_then(Native::as_u64),
            Some(4242)
        );
        assert!(
            process("source")
                .and_then(Native::as_str)
                .is_some_and(|source| source.contains("holds the server end"))
        );
        assert_eq!(
            process("found_by").and_then(Native::as_str),
            Some("connection_peer")
        );
    }

    #[test]
    fn a_process_or_a_column_that_could_not_be_read_is_said_with_its_reason() {
        let none = Ok(Vec::new());
        // No Wayland socket: The process is not read, and the reason is the
        // transport's own.
        let record = machine_state_record(
            "start",
            &texts(),
            &none,
            &none,
            (&no_display(), &nobody()),
            9,
        );
        assert_eq!(
            record
                .field("compositor_process")
                .and_then(Native::why_not_read),
            Some("no Wayland display: WAYLAND_DISPLAY is not set")
        );

        // The socket named a process whose stat file is gone: The number is
        // kept, and each value says why it is missing.
        let gone = Ok(ProcessRead {
            pid: 77,
            stat: Err(Fault::not_available("/proc/77/stat does not exist")),
        });
        let record =
            machine_state_record("end", &texts(), &none, &none, (&by_holder(77), &gone), 9);
        assert!(matches!(
            record.payload.at(&["compositor_process", "pid"]),
            Some(Native::I32(77))
        ));
        assert_eq!(
            record
                .payload
                .at(&["compositor_process", "utime_ticks"])
                .and_then(Native::why_not_read),
            Some("/proc/77/stat does not exist")
        );

        // A kernel line with no steal column, and a stat file cut short.
        let mut proc = texts();
        proc.stat = Ok("cpu  1 2 3 4\n".to_owned());
        let short = Ok(ProcessRead {
            pid: 5,
            stat: Ok("5 (x) S 1 5".to_owned()),
        });
        let record = machine_state_record("end", &proc, &none, &none, (&by_holder(5), &short), 9);
        assert_eq!(
            record
                .payload
                .at(&["cpu_ticks", "idle"])
                .and_then(Native::as_u64),
            Some(4)
        );
        assert!(
            record
                .payload
                .at(&["cpu_ticks", "steal"])
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(
            record
                .payload
                .at(&["compositor_process", "stime_ticks"])
                .and_then(Native::why_not_read)
                .is_some()
        );

        proc.stat = Err(Fault::not_available("/proc/stat does not exist"));
        let record =
            machine_state_record("end", &proc, &none, &none, (&no_display(), &nobody()), 9);
        assert_eq!(
            record.field("cpu_ticks").and_then(Native::why_not_read),
            Some("/proc/stat does not exist")
        );
    }

    #[test]
    fn the_machine_state_holds_what_proc_said_and_the_loads_that_were_running() {
        let loads = Ok(vec![
            r#"{"kind":"cpu","workers":4,"pid":4242,"started_ns":77}"#.to_owned(),
        ]);
        let inhibitors = Ok(vec![
            r#"{"command":"session inhibit","what":"idle","interfaces":"logind","pid":77}"#
                .to_owned(),
        ]);
        let record = machine_state_record(
            "start",
            &texts(),
            &loads,
            &inhibitors,
            (&no_display(), &nobody()),
            9,
        );
        let held = record
            .field("inhibitors_running")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(
            held[0].get("interfaces").and_then(Native::as_str),
            Some("logind")
        );
        assert_eq!(record.mechanism_id, "machine-state");
        assert_eq!(record.member, MEMBER);
        assert_eq!(record.field("when").and_then(Native::as_str), Some("start"));
        assert_eq!(record.field("processors").and_then(Native::as_u64), Some(2));
        assert!(matches!(
            record.payload.at(&["load_average", "one_minute"]),
            Some(Native::F64(one)) if (*one - 4.02).abs() < 1e-9
        ));
        assert_eq!(
            record
                .payload
                .at(&["load_average", "runnable"])
                .and_then(Native::as_u64),
            Some(5)
        );
        assert_eq!(
            record
                .payload
                .at(&["memory", "available_kb"])
                .and_then(Native::as_u64),
            Some(20_000_000)
        );
        let running = record
            .field("loads_running")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].get("kind").and_then(Native::as_str), Some("cpu"));
        assert_eq!(running[0].get("workers").and_then(Native::as_u64), Some(4));
    }

    #[test]
    fn what_could_not_be_read_is_said_and_never_made_up() {
        let mut proc = texts();
        proc.loadavg = Err(Fault::not_available("/proc/loadavg does not exist"));
        proc.meminfo = Ok("Nothing: 1 kB\n".to_owned());
        proc.available_parallelism = None;
        let no_place = Err(Fault::not_available("XDG_RUNTIME_DIR is not set"));
        let record = machine_state_record(
            "end",
            &proc,
            &no_place,
            &no_place,
            (&no_display(), &nobody()),
            9,
        );
        assert!(
            record
                .field("inhibitors_running")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert_eq!(
            record.field("load_average").and_then(Native::why_not_read),
            Some("/proc/loadavg does not exist")
        );
        assert!(
            record
                .payload
                .at(&["memory", "total_kb"])
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(
            record
                .field("loads_running")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(
            record
                .field("processors_available")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn the_report_says_how_the_run_ended_and_names_the_cap_when_it_was_hit() {
        let report = StreamReport {
            file: "soak.jsonl".to_owned(),
            ended: Ended::SizeCap,
            records_written: 1200,
            bytes_written: 1 << 20,
            size_cap_bytes: 1 << 20,
            asked_ms: 3_600_000,
            ran_ns: Some(125_000_000_000),
            by_member: vec![("ready".to_owned(), 300)],
            write_error: None,
            machine: None,
        };
        let said = report.to_text();
        assert!(
            said.contains("Ran 2 min 5 s of the 1 h 0 min asked for"),
            "{said}"
        );
        assert!(said.contains("The file reached its size cap"), "{said}");
        assert!(said.contains("--soak-cap"), "{said}");
        assert!(said.contains("ready"), "{said}");
    }
}
