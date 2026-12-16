# Capture format reference

A capture is the one document every `dsisee` command emits and every `dsitell` command reads. It is JSON.
`dsisee --json <command>` prints it on standard output and `dsisee <command> --out <file>` writes it to a
file; the two are the same document. `dsido` writes one too, of what it did: Its `tool` is `dsido`, and the
injector it ran is listed where a dissector is.

This page describes format version `v1`. The version changes when a member is renamed, removed or changes
meaning. Members that are added do not change it, so a reader has to pass over members it does not know.
`dsitell` refuses a document whose `schema_version` is not one it reads, and exits 2. This build reads `v1`
and no other. A capture in another version is refused whole and never read in part, and the refusal names
the version found, the program and version the document says wrote it, and the versions this build reads.

A capture holds what the machine said, verbatim. Nothing in it is an interpretation: No state, no verdict, no
classification. Those are what `dsitell` adds when it reads one.

A capture file the toolkit writes (`--out`, the file of a stream, `dsitell replay --out`) is created with mode
0600, readable by its owner only, since it holds what the machine said. The copies `dsitell bundle` and
`dsitell scrub` write are redacted to be passed on, and have the ordinary mode. The mode is part of how
the file is written and not of its content, so a copy of a capture has whatever mode the copying gave it.

## The envelope

```json
{
  "schema_version": "v1",
  "tool": "dsisee",
  "tool_version": "0.1.0",
  "timestamp": "2026-11-20T09:14:02.118340551+00:00",
  "host": "example-host",
  "clock": { "machine_id": "6d1f...", "boot_id": "0c7a1e52-...", "instrument_clock_id": 1 },
  "window": { "start": { ... }, "end": { ... }, "spans_two_clocks": false, "uncertainty_ns": null },
  "instrument": { "process_cpu_ns": 31400000 },
  "environment": { "wayland_display": "wayland-1", "xdg_runtime_dir": "/run/user/1000", "present": [ ... ] },
  "dissectors": [ ... ],
  "records": [ ... ]
}
```

| Member | Type | Meaning |
|---|---|---|
| `schema_version` | string | The format version, `v1`. Always first. |
| `tool` | string | The program that took the capture. |
| `tool_version` | string | That program's version. |
| `timestamp` | string or absent | The wall-clock time the capture was closed, RFC 3339, UTC. It is for a person. No record is stamped with it and nothing is computed from it. |
| `host` | string or absent | The kernel's host name. |
| `clock` | object | Which clock the instrument's stamps were read from. See below. |
| `window` | duration | From the instrument starting to observe until it stopped, on the instrument's clock. |
| `instrument` | object or absent | What taking the capture cost besides elapsed time. See below. |
| `environment` | object or absent | What the session offered the instrument. See below. |
| `dissectors` | array | Every dissector the command knew, with its outcome. See below. |
| `records` | array | Every record, in the order the dissectors ran and each produced them. |
| `stream` | object or absent | Present on a capture that was read from a stream, the form a long run writes. See "A capture written as a stream". A capture written as one document has none. |

A command may add members beside these, none of which is part of the capture:

| Member | Added by | Holds |
|---|---|---|
| `summary` | A `dsisee` or `dsido` command | What that command worked out from its own records: A count, a distribution, a classification. |
| `health` | `dsisee check`, `dsitell bundle`, `dsitell scrub` | The health summary and findings of the capture, as the build that wrote the file read it. |
| `redaction` | `dsitell bundle`, `dsitell scrub` | What was replaced with placeholders. In a copy `scrub` wrote, `redaction_covers` says the counts are the whole set's. |
| `replay` | `dsitell replay --out` | `read_by_version`, and the `health` and `timing` that build worked out. |

`dsitell` passes over all of them and reads the records. One command looks at one of them: `dsitell replay`
sets a stored `health` against the reading of the build at hand, and says where they differ. It never uses
the stored reading in place of the records.

A record's index is its position in `records`, counted from zero. `dsitell` names records by index, so the
order of `records` is part of a capture and must be kept by anything that rewrites one.

### `clock`

| Member | Type | Meaning |
|---|---|---|
| `machine_id` | string or null | The contents of `/etc/machine-id`. |
| `boot_id` | string or null | The contents of `/proc/sys/kernel/random/boot_id`. |
| `instrument_clock_id` | integer or absent | The POSIX clock id of the clock every `instrument_arrival` stamp was read from, as `clock_gettime` takes it: 1, `CLOCK_MONOTONIC`, on Linux. Absent, or `null`, in a capture written before the header recorded it. |

`CLOCK_MONOTONIC` restarts at every boot and is private to one kernel, so stamps from two captures line up
only when both identifiers match. An identifier that could not be read is `null`. It is never made up, since
an invented one would let two unrelated captures look comparable.

`instrument_clock_id` is what a clock that a protocol names by id is compared with. A time the compositor
gave on the clock `wp_presentation` announced (the `clock_id` of a `presented` record) is set against an
arrival only when that id and this one are the same number in every capture involved, and the captures
name one machine and one boot. A capture without the member takes no part in such a figure.

### `instrument`

| Member | Type | Meaning |
|---|---|---|
| `process_cpu_ns` | integer or null | CPU time the instrument's own process had used when the capture was closed, counted from the start of the process (`CLOCK_PROCESS_CPUTIME_ID`). Programs it ran, such as `pw-dump`, are separate processes and are not in it. |

| `pixel_reading` | object, or absent | Whether the contents of captured buffers were read, and what reading them cost. Absent from a capture written before pixel reading existed, which read none. |

The elapsed-time cost of the capture is `window`.

`pixel_reading` has these members. Every capture a current build writes has it, with `on` false and zeros
when no command was asked to read pixels.

| Member | Type | Meaning |
|---|---|---|
| `on` | boolean | A dissector was asked to read buffers' pixels (`--read-markers`). When false, no buffer's contents were touched. |
| `buffers_searched` | integer | Buffers whose pixels were read and searched for a screen marker. |
| `buffers_not_read` | integer | Buffers that were to be searched and whose memory could not be read. |
| `bytes_copied` | integer | Bytes copied out of buffers to read them. Memory that is already mapped is read in place and adds nothing. |
| `read_ns` | integer | The time the reading and searching took, added up over the buffers, on the instrument's clock. |

The figures are sums over the capture's `marker_read` records, each of which holds its own.

### `environment`

| Member | Type | Meaning |
|---|---|---|
| `wayland_display` | string or null | The value of `WAYLAND_DISPLAY`. |
| `xdg_runtime_dir` | string or null | The value of `XDG_RUNTIME_DIR`. |
| `present` | array of strings | What was found, of the things a dissector can need. |

The values of `present`:

| Value | Found when |
|---|---|
| `wayland_socket` | The socket `WAYLAND_DISPLAY` names exists. |
| `session_bus` | `DBUS_SESSION_BUS_ADDRESS` is set, or `bus` exists in the runtime directory. |
| `system_bus` | `/run/dbus/system_bus_socket` exists. |
| `pw_dump` | `pw-dump` is on `PATH`. |
| `pw_profiler` | `pw-profiler` is on `PATH`. |

This records presence only. What the compositor is, and every other fact about the desktop, is in the
records.

### `dissectors`

One entry per dissector, in the order they were considered.

| Member | Type | Meaning |
|---|---|---|
| `mechanism_id` | string | The dissector's name. Records carry the same string. |
| `finding_prefix` | string | A dotted name for reports, for example `capture.ext_image_copy`. |
| `function` | string | What the protocol serves: `session`, `protocols`, `capture`, `input`, `clipboard`, `outputs` or `audio`. The graph the audio function is read from is in the records of `pipewire-graph`, whose function is `capture`; `audio` is the function of the two audio streams. |
| `transport` | string | How the instrument reaches it: `host`, `dbus`, `wayland`, `program`, `libei` or `pipewire`. |
| `observability` | string | `polled`, `passive-evented` or `first-party` (the instrument takes part in the protocol as a client). |
| `gates` | object | `permission_dialog`, `needs_privilege`, `side_effects`: Three booleans. A dissector with any of them set is not run unattended. |
| `status` | string | The outcome. See the table below. |
| `record_count` | integer | How many of the capture's records are this dissector's. |
| `detail` | string or null | Why it did not run, or how it fell short. `null` when it ran. |
| `took` | duration or null | From the dissector being started until it returned, on the instrument's clock. `null` when it was never started. |
| `cut_short_by` | string or absent | Present when the dissector was ended for a reason that is the command's and not its own: `command_time_limit` (the command's `--timeout` ran out), `interrupted` (`SIGINT`, which Ctrl-C sends), `terminated` (`SIGTERM`), for a run with `--soak`, `size_cap` (its file reached `--soak-cap`) or `write_failed` (its file could no longer be written), or `until_file` (the file named with `--until-file` of `capture observe` appeared, which is the run ending as it was asked to, with exit code 0; a build from before 2026-11-28 does not know the word and refuses such a capture). A dissector that is ended is first asked to stop and has three seconds to hand back what it recorded. One that does keeps the `status` it returned with, usually `ran`, and its records are in the capture: The capture is whole up to the moment it was cut. One that handed nothing back (`took` says how long it had run), or whose turn had not come (`took` is `null`), has the status `timed_out` and no records, and `dsitell health` reads it as not examined. |

| `status` | Meaning |
|---|---|
| `ran` | It ran and returned its records. Zero records is possible: The dissector looked and there was nothing. |
| `skipped` | It was not started because a gate is closed. `detail` says which. |
| `not_available` | What it reads is not on this machine: No such bus, socket, program or interface. A faithful negative, not an error. |
| `refused` | It is there and said no, for example a declined permission dialog. |
| `failed` | It is there, was reached, and went wrong. |
| `timed_out` | No answer arrived within the limit. With `cut_short_by`, it was the command that ended, by its own limit or a signal, which says nothing about what the dissector reads. |

`record_count` is not zero only for `ran`, with one exception: A dissector or an injector that fell short
after it had recorded something hands those records back with its fault. Its status is then `refused`,
`failed`, `not_available` or `timed_out`, its `detail` says how it fell short, and its records, in the
capture, are what it saw until then.

A command that is the front of a dissector lists the one or two it ran. `observe` and `check` list all
twenty-one that a full build has, and fewer in a build without the `eis`, `capture`, `clipboard` or
`outputs` feature. A capture taken
by an older build lists fewer too: A reader has to cope with a dissector it knows not being listed.

## A capture written as a stream

A command run with `--soak <duration>` writes its capture while it runs, as lines of JSON, one value to a
line. It is the same capture in another form: A document exists only when its command has ended and holds
every record in memory until then, and a run of hours cannot be written that way.

```
{"schema_version":"v1","opened":{"tool":"dsisee","tool_version":"0.1.0","host":"example-host","clock":{...},"started":{...},"environment":{...},"soak":{"command":"capture observe","duration_ms":1800000,"size_cap_bytes":4294967296}}}
{"record":{"mechanism_id":"machine-state","member":"machine_state", ...}}
{"record":{"mechanism_id":"wlr-screencopy","member":"capture_output", ...}}
{"record":{"mechanism_id":"wlr-screencopy","member":"ready", ...}}
{"closed":{"timestamp":"2026-11-28T10:02:11.004118220+00:00","window":{...},"instrument":{...},"dissectors":[...],"ended":"ran_its_length","records_written":882,"bytes_written":406213}}
```

| Line | Holds |
|---|---|
| The first, `opened` | `schema_version`, and under `opened` what is known of the header before anything is recorded: `tool`, `tool_version`, `host`, `clock` and `environment` as in the envelope, `started` (the stamp the window starts at), and `soak`, what the run was asked for: The `command`, `duration_ms`, and `size_cap_bytes` (0 for no cap). |
| Each `record` | One record, as in `records`. Its index is its place among the record lines, counted from zero. |
| The last, `closed` | The rest of the header, known when the run has ended: `timestamp`, `window`, `instrument`, `dissectors`, how the run `ended`, and the `records_written` and `bytes_written` before this line. |

`ended` is `ran_its_length` (the dissector reached its own end), `size_cap` (the file reached the size given
with `--soak-cap`, and the run ended itself), `cut_short` (the time limit or a signal ended the command),
`fell_short` (the dissector fell short by itself) or `until_file` (the file named with `--until-file`
appeared, and the run ended there as it was asked to).

A record line is written when its dissector hands the record over, which is at each turn of its loop: After
each frame on the two Wayland capture protocols and in the animation, a few times a second in the witness,
and after each change of owner in `portal probe`. On the portal route of `capture observe` the session's
records are handed over when the session is open, before the stream is read, and then the records of each
event of the PipeWire stream when the event ends: A change of state, a parameter, or a buffer with what was
read of it. A buffer's records are written after the buffer went back to its producer and before the next
buffer of the same event is dequeued, so in a long run a second buffer that was ready in one event is
stamped that much later; a stream delivers one buffer an event unless the instrument fell behind. Until
then the record is in memory, and nowhere else. The file is flushed after every hand-over. So a run that is killed loses at most the records of one turn, and leaves a file with no
`closed` line and perhaps half a line at its end.

A stream's records are in the order they were handed over, which on every route but one is the order they
arrived in. The one: A portal session that asked for a virtual monitor has a second client watch the
`wl_output` globals, whose records are handed over when the session has ended. In a stream they therefore
follow the PipeWire stream's records, where in a capture written whole they stand among them by arrival
time. Each carries the time it arrived, and the lenses that set an output's appearance against the
session read that time.

A reader accepts that. A stream with no `closed` line is read as far as it goes: Its `dissectors` are an
empty list, its `instrument` is absent, and its `window` ends at the arrival of the last record, in a stamp
whose role is `last_record_of_unclosed_stream`. A last line that is not whole JSON is left out. Any other
line that cannot be read, or a line after `closed`, makes the file no capture. Every `dsitell` command reads
a stream wherever it reads a capture, and the capture it then has carries `stream`:

| Member | Type | Meaning |
|---|---|---|
| `closed` | boolean | Whether the file has its `closed` line. |
| `ended` | string or null | `ended` of the `closed` line. Null for a stream that is not closed. |
| `asked` | object | `soak` of the first line. |
| `records_read` | integer | Record lines read. |
| `torn_last_line` | boolean | The last line was not whole and was left out. |

In a stream, `record_count` of a dissector and `pixel_reading` of `instrument` are counted over every record
that was written, as they are handed over.

What a run with a stream holds in memory is the records of one turn of its dissector's loop, and a buffer of
64 KiB in front of the file. Reading is another matter. `dsitell timing --series` reads a stream one line at
a time and keeps eight bytes for each length of the figure it follows, so a file of any size is read. Every
other command reads the whole stream into memory first, as it reads a document, and needs several times the
file's size to do it (an estimate, not measured).

### `machine-state`

Every command that records for a window, makes a long run with `--soak` or drives the machine records the
machine's state when it starts and when it ends, and with `--machine-every <duration>` at that interval
between. `dsisee observe` and `dsisee check`, which read once, write none. It is the instrument's own
reading of `/proc` and is listed among `dissectors` like one, as `machine-state` (function `machine`),
with every record counted under it. Release 0.4.2 and earlier wrote it only in a run with `--soak` and
from the two `dsido load` commands.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `machine_state` | snapshot | `inhibitors_running`, described under the table; `when` (`start` or `end`, and `interval` with `--machine-every`; `reference_start` and `reference_end` for the two readings of the quiet window `dsisee capture observe --quiet-reference` holds before the run, which belong to no run); `processors`, the `processor` lines of `/proc/cpuinfo`; `processors_available`, the processors this process may run on; `load_average` with `one_minute`, `five_minutes`, `fifteen_minutes`, and `runnable` and `entities`, the two numbers of the fourth field of `/proc/loadavg`; `memory` with `total_kb`, `available_kb`, `free_kb` and `swap_free_kb` from `/proc/meminfo`; and `loads_running`, a list with the note of each `dsido load` whose process was running (`kind`, `workers` or `megabytes`, `pid`, `started_ns`, `duration_ms`); and the processor times, `clock_ticks_per_second`, `cpu_ticks`, `compositor_process`, `socket_creator` and `connection_peer`, described under the table | `observed` |

Each value is as it was read, or not read with the reason: A file that could not be read, a line that is not
there. `loads_running` is not read where `XDG_RUNTIME_DIR` is not set, since the notes are files under
`$XDG_RUNTIME_DIR/lamco-dsi-tools`. An empty list says that the directory was looked in and no load of this
toolkit was running; it says nothing of any other program.

`inhibitors_running` is the same for the idle inhibitors `dsido session inhibit` and `dsido screen animate
--inhibit-idle` hold: A list with the note of each such command whose process was running (`command`,
`what`, `interfaces`, the interfaces a lock is held through, `pid`, `started_ns`). A capture of a build from
before 2026-11-28 has no such member.

`when` is `start`, `end` or `interval`. In a stream a reading at an interval is written when it is made; in
a capture written whole the readings at an interval follow the dissector's records and the reading at the
end follows those, and each has its arrival time, which is what a reader orders them by.

The processor times are counters as the kernel keeps them, for a reader to subtract. Nothing in the
capture is a difference, a rate or a converted figure.

| Field | Type | Meaning |
|---|---|---|
| `clock_ticks_per_second` | u64 | How many of the kernel's clock ticks are a second, as the kernel told the instrument's process when it started (the auxiliary vector's `AT_CLKTCK`). The unit of every `_ticks` value and of `cpu_ticks`. |
| `cpu_ticks` | map | The first line of `/proc/stat`: The time all processors together spent in each state since boot, as `user`, `nice`, `system`, `idle`, `iowait`, `irq`, `softirq`, `steal`, `guest` and `guest_nice`, each a u64. `steal` is the time a virtual machine's processors were ready and its host ran something else. The kernel counts `guest` inside `user` and `guest_nice` inside `nice`. A column the kernel's line does not have is not read. |
| `compositor_process` | map | The compositor's process: `source`, how it was found, in words; `found_by`, `connection_peer`, `listening_holder` or `socket_creator` (below); `why_not_connection_peer`, text, only where `found_by` is `listening_holder` or `socket_creator`; `why_not_listening_holder`, text, only where `found_by` is `socket_creator`; `pid`, i32; `comm`, the name its stat file gives, which the kernel cuts at 15 bytes; `utime_ticks` and `stime_ticks`, its processor time in user and in system mode, all its threads together (fields 14 and 15 of `/proc/<pid>/stat`); and `starttime_ticks`, when it started, after boot (field 22). |
| `socket_creator` | map | The process `SO_PEERCRED` names for the instrument's connection, which is the one that set the display socket listening: `source`, in words; `pid`, i32; `uid`, u32; `comm`, from `/proc/<pid>/comm` when it was named. Not read, with the reason, where it could not be asked. |
| `connection_peer` | map | The search for the process that holds the server end of the instrument's connection: `client_inode`, u64, the inode of the instrument's end; `peer_inode`, u64, the inode of the other end, as the kernel's socket diagnostics gave it; `holders`, a list with each process whose `/proc/<pid>/fd` holds `socket:[<peer_inode>]`, as `pid`, `ppid` (field 4 of its stat file) and `comm`, each not read with the reason where it could not be; `processes_searched` and `processes_not_readable`, u64, the process directories under `/proc` that were looked in and those of them whose descriptors could not be read, which are the processes of other users; `taken`, i32, the holder taken, or not read with why none was; and `taken_because`, text, where one was. The whole member is not read, with the reason, where the search was not made or failed. |
| `listening_socket` | map | The search for the processes that hold the listening display socket: `source`, in words; `path`, the display's path as the instrument resolves it; `lines_read`, u64, the socket lines of `/proc/net/unix`; `lines_not_read`, u64, those not in the kernel's form; `lines_with_path`, u64, those whose name is the path, in any state; `listening_inodes`, a list of u64, the inodes of the listening lines among them; `inode`, u64, the listening socket's inode where there is one such line, or not read with why; and where there is, `holders`, `processes_searched`, `processes_not_readable`, `taken` and `taken_because` as in `connection_peer`. Where no inode was found, `taken` is not read with the same reason and there are no holders. The whole member is not read, with the reason, where the lookup was not made or `/proc/net/unix` could not be read. |

The process is found once, when the command starts, and never looked up by a name. The instrument opens a
Wayland connection of its own and waits for the compositor to answer a first round trip, so that the
compositor has accepted it. While the connection is open it reads two things:

- `socket_creator`: `SO_PEERCRED` on the connection, which gives the process that made the socket. On a
  desktop where another process makes the socket and hands it to the compositor, as `kwin_wayland_wrapper`
  does for `kwin_wayland`, that is the other process, which spends next to no processor time.
- `connection_peer`: The inode of the other end of the connection, through one `SOCK_DIAG_BY_FAMILY`
  request with a `unix_diag_req` on a `NETLINK_SOCK_DIAG` socket, and then every process whose descriptors
  hold that socket. The request is sent only where the kernel's `unix_diag` is already loaded or built
  in, since the kernel loads that module on a request for a Unix socket and the instrument loads no
  module; anywhere else the member is not read and says so.
- `listening_socket`: The listening socket's inode from `/proc/net/unix`, which any user may read and
  which loads nothing, and then every process whose descriptors hold that socket, by the same search. The
  line taken is the one whose name is the display's path byte for byte (`$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY`,
  or `WAYLAND_DISPLAY` where it is absolute), whose flags include `__SO_ACCEPTCON` (`00010000`) and whose
  state is `SS_UNCONNECTED` (`01`), as `unix_seq_show` in `net/unix/af_unix.c` of Linux 6.12.58 writes
  them. A name is compared as written and never resolved. No such line, or more than one, gives no inode.
  The lookup is not made where the path is not absolute, or where the connection was made on a descriptor
  `WAYLAND_SOCKET` named, which says nothing of a path. `/proc/net/unix` lists the sockets of the reader's
  network namespace only, so an instrument in a namespace of its own finds no line.

One rule takes a holder in both searches: The one process that holds the socket, whether or not it made
it. Of two holders, where one is the process `SO_PEERCRED` named and the other's parent is that process,
the other is taken; a wrapper that made the listening socket and keeps it while its child serves on it is
that case. Any other set of holders, none included, takes no process. The two searches are tried in order:
Where a holder of the server end is taken, `compositor_process` is that process and `found_by` is
`connection_peer`. Where none is and a holder of the listening socket is, it is that one, `found_by` is
`listening_holder`, and `why_not_connection_peer` says why the first took none. Where neither is, it is the
socket's creator, `found_by` is `socket_creator`, and `why_not_connection_peer` and
`why_not_listening_holder` say why: A search was not made, failed, found no holder it could read, or found
holders the rule takes none of. Both searches are recorded whichever decided. Each reading then reads the
taken number's stat file. Three things follow, and a reader has to know them:

- `found_by` says which process the figures are of. Where it is `socket_creator` on a desktop whose socket a
  wrapper makes, they are the wrapper's, and `comm` says which it is.
- Two readings are of one process only where `pid` and `starttime_ticks` are both the same: The kernel
  gives a number out again.
- A compositor that was started anew during the run is another process, and the number read at the start
  is then of nothing or of something else.

With no Wayland socket, `compositor_process`, `socket_creator`, `connection_peer` and `listening_socket` are not read, with the
transport's reason. With a number whose stat file could not be read, `pid` is there and each value from the
file is not read with the reason. A capture of release 0.4.2 or earlier has none of these members. A
capture of a build that recorded the processor times before the search was added has no `found_by`, `socket_creator` or
`connection_peer`, and its process is the one `SO_PEERCRED` named for a connection the instrument closed at
once. A capture of a build from before the listening socket's lookup has no `listening_socket` and no
`why_not_listening_holder`, and its `found_by` is never `listening_holder`.

### `session-state`

A command that records for a window, makes a long run or drives the machine has the display session
followed beside its dissector: The login session the compositor runs in, which is another than the
command's own when it was started from a remote shell. It is the instrument's own reading, on the system bus and as a Wayland
client, and is listed among `dissectors` like one, as `session-state` (function `session`), with its
records counted under it. `dsisee observe` and `dsisee check`, which read once, write none. In a stream the
records are written where each thing happened; in a capture written whole they follow the dissector's own
records, and each has its arrival time, which is what a lens reads.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `display_session` | snapshot | The session that is followed. `when` (`start` or `end`). At the start, `found_by`, the first of four ways that named a session: `compositor_pid`, logind's `GetSessionByPID` of the process on the other end of the Wayland socket, which the kernel names (`SO_PEERCRED`); `display_session`, the `Display` property of the user object (the compositor's user where the socket named a process, the instrument's otherwise); `graphical_session_on_seat`, a session among the user's `Sessions` that is on a seat with the `Type` `wayland` or `x11` and the `Class` `user`, the active one first; and `pid`, the session of the instrument's own process, which is the last resort and need not be the one the display is of. It is not read, with the reason, when no session was found or logind could not be asked. `chosen_because`, the same in a sentence. `asked`, a list of each thing that was asked on the way (`what`: `GetNameOwner`, `SO_PEERCRED of the Wayland socket`, `GetSessionByPID of the compositor`, `GetUserByPID`, `User.Display`, `User.Sessions`, `GetSessionByPID of the instrument`) with what it `answered`, an object path, a process number or a list of paths, or the fault as not read. `candidates`, every session that was named: `object_path`, `named_by` (the entries of `asked` that named it), `session_id`, `type`, `class`, `seat` (the seat's identifier, empty for a session on no seat), `state`, `active` and `remote` as the session's object gave them, `chosen`, true for the one taken, and `instruments_own`, true for the session of the instrument's process. `instrument_in_display_session`: True, false, or not read where logind named no session for the instrument's process, as it does for a program the user's service manager started. `object_path`. Then the session's properties as read: `session_id`, `type`, `class`, `seat`, `remote`, `state`, `active`, `idle_hint`, `locked_hint` and `idle_since_monotonic_us`, each not read with the reason where it could not be read. `watching`, true when the session object's signals are subscribed to. `inhibitors_running`, as in `machine_state`. At the end also `signals_recorded` | `observed` |
| `instrument_session` | snapshot | Only where the instrument's own process is in another session than the one followed, as a command started from an SSH login is. `when` (`start` or `end`), `object_path`, `display_session` (the path of the session that is followed), `what`, a sentence that says what the record is, and the session's properties as in `display_session`. The session is read at both ends and not followed: No signal of it is subscribed to, and no lens sets a figure against it | `observed` |
| `own_session` | snapshot | Written by builds from before 2026-11-28 in the place of `display_session`: The session of the instrument's own process, with `found_by` `pid`, or `display_session` when the process was in no session and its user's `Display` was taken, and `asked` with `GetSessionByPID`, `GetUserByPID` and `User.Display`. It has no `candidates`, `seat` or `remote`. A reader takes it as the session that was followed, and with `found_by` `pid` it is the display session only when the command was started inside it |
| `session_changed` | event | One `PropertiesChanged` signal of `org.freedesktop.login1.Session`: `changed`, a map of the properties as logind named and sent them (`LockedHint`, `IdleHint`, `IdleSinceHint`, `IdleSinceHintMonotonic`, `Active`, `State` and whatever else changed); `invalidated`, the properties it named without a value; and `read_after`, for `LockedHint`, `IdleHint`, `Active` and `State` among those, what a read that followed gave | `observed`, the arrival. Where the signal carried `IdleSinceHintMonotonic`, also `idle_since` on `kernel_monotonic`: logind's own time of the last change of the idle hint, which it gives in microseconds of `CLOCK_MONOTONIC` |
| `session_signal` | event | `signal`: `Lock` or `Unlock`, the session object's signals. Each is the session being asked to lock or unlock; whether it did is what `LockedHint` then says | `observed` |
| `output_power_watch` | snapshot | `interface` (`zwlr_output_power_manager_v1`), and `outputs_watched`, the number of outputs whose power object is listened to, or not read with the reason: The compositor does not advertise the manager, there is no Wayland display, or the build has no feature that brings the definition in | `observed` |
| `output_power_mode` | event | One `mode` event of an output's `zwlr_output_power_v1`: `global` and `name` of the `wl_output`, and `mode` with `raw` and `name` (`on` or `off`). An object the compositor answered with `failed` has `mode` as not read. The first event of each output is its state when the watch began | `observed` |

A lock, an unlock and a change of `Active` have the arrival alone: logind gives no time for them. The watch
sends `get_output_power` and nothing else to the compositor, and calls no method of logind that changes a
session. `KWin`'s own `org_kde_kwin_dpms` is not read. The object paths and the identifiers of the sessions
are in these records, and whether a session is remote; no user name and no remote host is. An idle
inhibitor's records are set against the same spans, so `SOAK-005` and `SOAK-006` are of the display session.

## Stamps, clocks and durations

A stamp is one reading of one named clock.

| Member | Type | Meaning |
|---|---|---|
| `clock` | string | The clock the value was read from. |
| `value_ns` | integer | The reading, in nanoseconds. |
| `role` | string | What the time means: `observed`, `requested`, `presentation`, `phase_start`, and so on. |

| `clock` | What it is |
|---|---|
| `instrument_arrival` | The instrument's own `CLOCK_MONOTONIC`, read when it observed something or did something. The capture's `clock` member says which machine and boot it belongs to. |
| `compositor_monotonic` | A time the compositor gave, on its own clock: A frame's presentation time, or the `pts` of a screen cast buffer. |
| `kernel_monotonic` | A time PipeWire reported: For a graph cycle, in a stream's time report (`pw_time.now`), or as the `pts` of an audio buffer's header. Also the time the compositor says a frame was presented, when it named clock 1 for it. |
| `client_monotonic` | A time another client gave. No dissector writes it yet. |
| `wall` | A wall-clock time. No dissector writes it yet. |
| `process_cpu_time` | CPU time of the instrument's process. It appears only in `dsitell timing`, never in a record. |
| `none` | The value is not a time on any clock. No dissector writes it yet. |

Two clocks can share units and still count from different starting points. `compositor_monotonic` and
`instrument_arrival` are both monotonic nanoseconds and are kept apart for that reason: Nothing says they
share a starting point, and subtracting one from the other gives a number that looks like a measurement and
is not one.

A duration is the two stamps it lies between.

| Member | Type | Meaning |
|---|---|---|
| `start` | stamp | Where it begins. |
| `end` | stamp | Where it ends. |
| `spans_two_clocks` | boolean | The two stamps are on different clocks. Such a duration has no length. |
| `uncertainty_ns` | integer or null | How far off the length may be. `null` means it was not estimated, which is different from zero. The durations of `dsitell audio` carry one: One buffer period of the stream a marker was heard on. |

The length is `end.value_ns` minus `start.value_ns`, and only when `spans_two_clocks` is false.

## A record

```json
{
  "mechanism_id": "wayland-registry",
  "finding_prefix": "protocols.wayland_registry",
  "member": "wl_registry.global",
  "kind": "event",
  "stamps": [ { "clock": "instrument_arrival", "value_ns": 4210012345678, "role": "observed" } ],
  "instrument_arrival_ns": 4210012345678,
  "batch_ref": null,
  "correlation": null,
  "resource": { "kind": "global", "id": 41, "phase": "created" },
  "payload": { "map": [ ["name", { "u32": 41 }], ["interface", { "str": "wl_shm" }], ["version", { "u32": 2 }] ] }
}
```

| Member | Type | Meaning |
|---|---|---|
| `mechanism_id` | string | The dissector that wrote the record. |
| `finding_prefix` | string | The dissector's dotted name. |
| `member` | string | The native name of what was recorded: An event, a request, a property group. Protocol members keep the protocol's own name. |
| `kind` | string or object | How the fact was known. See below. |
| `stamps` | array of stamps | Times the protocol gave, each with its clock, and the instrument's own stamps. Zero or more. |
| `instrument_arrival_ns` | integer | When the instrument observed it, on `instrument_arrival`. Every record has it, whatever `stamps` holds. |
| `batch_ref` | integer or null | The group this record belongs to. For screen capture it is the frame's serial. |
| `correlation` | object or null | A key that ties the record to others: `{"id": n}` for a key the protocol assigned, `{"positional": n}` for one that depends on order. |
| `resource` | object or null | The long-lived thing the record concerns: `kind` (a native word such as `session`, `frame`, `global`, `device`), `id`, and `phase` (`created`, `updated` or `removed`). |
| `payload` | native value | The content, verbatim. See below. |

`kind` is one of:

| Value | Meaning |
|---|---|
| `"event"` | The protocol sent it. |
| `"snapshot"` | A full read of a state at one moment, replaceable by the next read. |
| `{"op": {"initiative": "protocol_push"}}` | Something the instrument did, such as a request it sent. `peer_pull` is an operation a peer demanded. |
| `{"sample": {"interval_ms": n}}` | One of a series read at an interval. No dissector writes it yet. |
| `"derived"`, `"continuous_stream"` | Reserved. No dissector writes them. |

### Native values

A payload is a tree of tagged values. The tag keeps the type the protocol used, so a 32-bit count and a
64-bit one stay different.

| JSON | Value |
|---|---|
| `"null"` | The protocol's own "no value". |
| `{"bool": true}` | A boolean. |
| `{"u32": 7}`, `{"u64": 7}`, `{"i32": -7}`, `{"i64": -7}` | An integer of that width. |
| `{"f64": 0.5}` | A floating-point number. |
| `{"str": "text"}` | A string. |
| `{"bytes": [1, 2, 3]}` | Raw bytes. |
| `{"list": [ ... ]}` | An ordered list of values. |
| `{"map": [ ["key", value], ... ]}` | Named fields as a list of pairs, so that the protocol's field order and field names survive. |
| `{"opaque_res": {"kind": "...", "meta": [ ... ]}}` | A resource that is not a value, such as a file descriptor. `kind` is `live_handle`, `consumable` or `snapshotable`. `portal-screencast` writes one for the PipeWire remote. |

A JSON document a program printed (a `pw-dump` object, a profiler entry) is recorded by the same rules: An
object becomes a `map` in its own key order, a non-negative integer a `u64`, a negative one an `i64`, any
other number an `f64`.

A fact that was looked for and could not be read is recorded in the place of the value as

```json
{ "map": [ ["not_read", { "str": "the reason" }] ] }
```

It is never a default: An empty string or a zero would read as an observation.

A number that a protocol defines as one of an enumeration, or as a set of bits, is recorded as the number
and, beside it, the protocol's own names:

```json
{ "map": [ ["raw", { "u32": 3 }], ["name", { "str": "DmaBuf" }] ] }
{ "map": [ ["raw", { "u32": 11 }], ["names", { "list": [ { "str": "monitor" }, { "str": "window" } ] }], ["unnamed_bits", { "u32": 8 }] ] }
```

`name` is absent when the protocol's definition, as this build knows it, has no name for the number. It is
never guessed. `names` lists the bits that are set and have a name; `unnamed_bits` holds the set bits that
have none and is absent when there are none. `raw` is always what was sent.

## What each dissector records

Each entry gives the dissector's `mechanism_id`, when it runs, and its members. Every record has
`instrument_arrival_ns`; "stamps" below says what else it carries.

### A round trip the compositor did not answer

A Wayland client sets itself up with round trips: It sends `wl_display.sync` and reads until the compositor
answers, which is when everything the compositor had to say first has arrived. Every such round trip has
ten seconds, and ends at once when the command is ended from outside. One that was not answered is written
as a record by the client that made it, under that client's `mechanism_id`, and the dissector, driver or
injector then ends as `timed_out` with the records it had until then. This holds for `ext-image-copy`,
`wlr-screencopy`, `input-witness`, `ext-data-control` and `wlr-data-control` and their drivers,
`wayland-outputs` and `inject-wlr`. The driver `set-wlr-output` writes the same member with fields of its
own, listed with it below.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `round_trip_unanswered` | event | `purpose` (what the round trip was to bring, in words: `the names of the outputs`, `the window's first configure` and the like), `ended_by` (`out_of_time`, or `command_ended` when the command was ended meanwhile) and `wait_ms` (the wait the round trip had). Events the compositor sent before the wait ended are in the capture; nothing says it sent all of them | `observed` |

A compositor that accepts the connection and answers nothing is caught before any client has a record to
write: The first round trip on every connection has the same ten seconds, and the dissector ends as
`timed_out` with no records. The registry is read after it by a round trip that cannot be given a limit of
its own, so a compositor that answers the first and stops before the registry is read is ended by the
command's time limit and nothing sooner.

### What a capture read of its buffers' pixels

No capture route reads a buffer's contents unless its command was given `--read-markers`. With the flag,
each of the three routes (`ext-image-copy`, `wlr-screencopy` and `portal-screencast`) writes these two
members under its own mechanism:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `pixel_reading` | op | Written once, before the first buffer: `on` (true), `looks_for`, `keeps` (what of the pixels a reading keeps, which names the figures of `rows_held` since 2026-12-04) and `memory`, what the buffers' pixels are read from | `observed` |
| `marker_read` | derived | One for each buffer whose pixels were looked at, see below | `read_started` and `observed` |

A `marker_read` record has the `batch_ref` of the buffer it is about, the frame's serial on the two Wayland
routes and the buffer's index in its stream on the portal route, and that frame's or stream's `resource`,
so the buffer's own arrival is the `ready` or the `buffer` record of the same batch. Its two stamps are when
the reading began and when it ended, both on the instrument's clock, and its `instrument_arrival_ns` is the
second. Its kind is `derived`: It is what the instrument made of the pixels, and it holds none of them.

| Field | Type | Meaning |
|---|---|---|
| `outcome` | string | `decoded`, `not_decodable` (a marker's finder rows and rails were found, and its cells carry no valid check value), `not_found` (the pixels were read and show no marker) or `not_read` (the buffer's memory was not read) |
| `counter` | integer | With `decoded`: The marker's counter, 0 to 65535 |
| `emitter` | string | With `decoded`: `animation` for a marker `dsido screen animate` drew, `witness` for one `dsisee input witness --markers` drew |
| `found_at` | map | With `decoded` and `not_decodable`: `x`, `y`, `width`, `height` of the marker's block of 7 by 7 cells, in buffer pixels |
| `confidence` | number | With `decoded` and `not_decodable`: From 0 to 1, the smallest distance of any cell's mean luma from the middle of the range, as a fraction of half the range. 1 is cells of pure black and white |
| `orientation` | string | With `decoded`: `as_stored`, or `flipped_vertically` when the rows had to be read from the bottom up |
| `reason` | string | With `not_decodable` and `not_read`: Why. A DMA-BUF that neither the PipeWire client library nor the helper mapped begins with `DMA-BUF not mappable` and ends with the data flags the buffer came with, as in `(its data flags: READABLE, WRITABLE)`. A DMA-BUF of a stream whose format is fixed on a modifier other than the linear one begins with `modifier <number> is not linear`, whether the library mapped it or not. One the helper refused begins with `the instrument's DMA-BUF helper did not read it:` and goes on with the helper's own words, which name the call and the kernel's error. One libgbm did not map begins with `libgbm did not map rows` and ends with the error libgbm answered with |
| `memory` | string | What the pixels were read from, or would have been. For a `DmaBuf`: Whether the library mapped it, the data flags its producer set and whether they name it mappable, the layout the stream's format names (a modifier, or none but the implicit one), and, for one read through the helper, that the helper mapped it read-only with `DMA_BUF_IOCTL_SYNC` around the copy |
| `read_path` | string or absent | The path the buffer was read through, or was tried through and refused. `mapping of the PipeWire client library` for memory the library mapped, and `helper mmap, read-only, synced` for a linear DMA-BUF read through the helper crate, on the portal route. `libgbm map (gbm_bo_map), read-only` for a DMA-BUF the instrument allocated through libgbm on `ext-image-copy` with `--buffers dmabuf`, read through libgbm's own mapping; a capture of a build before 2026-12-04 names the helper's path there, for a linear one. Absent where no path was tried, and for a buffer of shared memory on the two Wayland routes, which has one path |
| `map_stride` | integer or absent | With `read_path` `libgbm map (gbm_bo_map), read-only`, and only where the mapping was made: The stride, in bytes, at which libgbm's mapping laid out the rows that were read last, which need not be the stride the buffer was allocated with. The rows are read at this stride |
| `rows_held` | map or absent | With `not_found` and `not_decodable`: Figures of what the rows searched held, see below. Absent with `decoded` and `not_read`, and in every capture of a build before 2026-12-04. Where the rows in hand were fewer than the buffer's geometry needs, it is `{"not_read": <reason>}` |
| `pixel_format` | string or `"null"` | The buffer's pixel format, by the name `wl_shm` or SPA gives it. Null when the format was not known |
| `bytes_copied` | integer | Bytes copied out of the buffer. Zero for memory read in place. Through the helper, the rows it copied: The whole buffer until a marker was found, and after that the rows the marker was in. Through libgbm's mapping the same, at the mapping's stride |

`rows_held` is counted in the same pass over the bytes the search had in hand, before the reading's
`observed` stamp, so its cost is inside the reading's two stamps. The rows are every row of the buffer,
and a pixel is the four bytes `width` of a row holds in order: The bytes a stride holds past them are not
looked at. The four places of a pixel are in the order of the bytes in memory, and which color each is,
is what `pixel_format` says.

| Member | Type | Meaning |
|---|---|---|
| `rows` | integer | The rows searched |
| `pixels` | integer | The pixels searched, `width` times `rows` |
| `all_zero` | integer | Pixels whose four bytes are all zero |
| `color_zero` | integer | Pixels whose three color bytes are zero, whatever the fourth holds. Those of `all_zero` are among them |
| `only_value` | list of four integers, or absent | The four bytes every pixel had, in the order of memory, when every pixel had the same. Absent when there was more than one value |
| `distinct_values` | integer or absent | How many distinct values of four bytes the pixels had, when there were no more than 256 |
| `distinct_values_more_than` | integer or absent | 256, in the place of `distinct_values`, when there were more: Counting stopped there. Exactly one of the two is present |
| `byte_min` | list of four integers | The smallest byte in each of the four places of a pixel, in the order of memory |
| `byte_max` | list of four integers | The largest byte in each of the four places |
| `rows_like_first` | integer | Rows whose pixels are byte for byte those of the first row, the first among them |

No image can be rebuilt from these figures. None belongs to a place in the buffer, none is a value of
one row or one column, and none says how often a value stood in the buffer, other than zero: There is no
position, no histogram and no value of a row. A value is kept only where every pixel had it, and one
color is not an image. They say what the buffer held as a whole: Nothing but zero bytes, one color, a few
values or many, and whether its rows repeat.

The marker is a square of 9 by 9 cells, each solid black or white: A quiet zone of light cells one cell
wide, around a block of 7 by 7 whose first and last rows are the finder (dark, light, three dark, light,
dark), whose first and last columns are dark, and whose 25 inner cells carry, row by row from the top left
and the most significant bit first with light for 1, one bit for the emitter (0 the animation, 1 the
witness), the counter in 16 bits, and a CRC-8 (polynomial 0x07, started at 0xFF) over the three bytes
emitter, counter high, counter low. A window draws each cell 24 pixels of its buffer wide and high, or
smaller, down to 6, where it has less room.

The main package maps nothing itself. A frame of the two Wayland protocols is in a `wl_shm` pool the
instrument made over a file of its own, and is read back through that file: The rows the last marker was
in first, and the whole buffer when it is not there. A buffer of a screen cast is read where the PipeWire
client library mapped it, which is asked of the library only with the flag, so a `MemFd` or `MemPtr` buffer
is read, and a `DmaBuf` where the library mapped it. A `DmaBuf` the library did not map is read through
the helper crate when the stream's format is fixed on the linear modifier, and in no other case; the
portal route's section below says how. A DMA-BUF the instrument made on `ext-image-copy` with `--buffers
dmabuf` is read through libgbm's own read-only mapping (`gbm_bo_map` with `GBM_BO_TRANSFER_READ`, through
the `gbm` crate's safe `map`), whatever modifier libgbm chose for it, since the mapping gives linear rows
of any buffer libgbm made: A driver whose buffers are tiled, or live in memory a raw `mmap` does not see,
as virgl's do on virtio-gpu, has the mapping copy them back. The rows are copied out of the mapping at its
stride, which `map_stride` gives, and the mapping is let go before they are searched. Only
`--no-dmabuf-map` turns this off, and such a buffer is then `not_read`, with the reason. A mapping libgbm
refused is `not_read` with libgbm's words and the path. The `memory` of each names the render node and the
modifier. A capture of a build before 2026-12-04 read such a buffer through the helper, and only a linear
one. Four-byte pixel formats are read (`Xrgb8888`, `Argb8888`,
`Xbgr8888`, `Abgr8888`; `BGRx`, `BGRA`, `RGBx`, `RGBA`) and any other is `not_read`.

### `compositor-identity`

Runs always. Function `session`. Its records are `snapshot`s with one `observed` stamp.

| `member` | Payload fields |
|---|---|
| `environment_variable` | `name` (`XDG_CURRENT_DESKTOP`, `XDG_SESSION_TYPE` or `WAYLAND_DISPLAY`), `value` (the value, or not read when the variable is not set), `source`. One record per variable. These are what the session was told about itself and are not observations of the compositor. |
| `compositor_process` | `source`, then either `process` (not read, with the reason) or `socket`, `pid`, `uid`, `name` and `executable`. The process is the one the kernel names for the listening end of the Wayland socket. |
| `compositor_version` | `compositor` (the name the version method was selected under), `selected_by`, `matched_name` (the program name the method was matched on, present only when it is not the recorded process name: A wrapper's leading dot and `-wrapped` suffix were taken off, or the executable's file name was used because the kernel cut the process name short), `command`, `answers_for` (`running compositor` or `installed program`) `raw_output` (what the command printed, whole, or not read) and, only when the command answered with a JSON document (`swaymsg -t get_version`, `hyprctl version -j`), `version`: A map of the members of that document that state the version, in its own names and of its own kinds, each present only when the answer has it (`human_readable`, `variant`, `major`, `minor`, `patch`, `version`, `tag`, `commit`, `branch`), or not read with the reason when the output starts as a JSON document and cannot be read as one or holds none of them. One record per command tried. When no method is known for the compositor there is one record with only `raw_output`, not read, with the reason. An answer that is text has no `version`: No number is cut out of a line of text. `dsitell` reads the version from `raw_output` by the same rule, so a capture written before `version` existed reads the same. |

### `libei-install`

Runs always. Function `input`. Snapshots with one `observed` stamp.

| `member` | Payload fields |
|---|---|
| `development_package` | `library` (`libei` or `libeis`), `command`, `version` (what `pkg-config` printed, or not read), `caveat`. |
| `runtime_library` | `library`, `found`. When found: `path`, `soname_version`, `library_version` (or not read when the file name has only the soname version), `source`. When not: `searched`, the list of directories looked in. |

### `logind`

Runs when the system bus is there. Function `session`. One snapshot per login session, with one `observed`
stamp and a `session` resource.

| `member` | Payload fields |
|---|---|
| `session_state` | `session_id`, `uid`, `user`, `seat`, `object_path`, `active`, `state`, `idle_hint`, `locked_hint`, `type`, `class`. Each of the last six is the property as read, or not read with the reason. |

### `wayland-registry`

Runs when the Wayland socket is there. Function `protocols`. One `event` per global, all stamped with the
time the registry round trip had been read, each with a `global` resource.

| `member` | Payload fields |
|---|---|
| `wl_registry.global` | `name`, `interface`, `version`, exactly as advertised. |

### `portal`

Runs when the session bus is there. Function `protocols`. Snapshots with one `observed` stamp, and events for
name-owner changes when run with a duration.

| `member` | Payload fields |
|---|---|
| `frontend` | `bus_name` (`org.freedesktop.portal.Desktop`), `has_owner`, `owner` (the connection's unique name, or `"null"`), and when there is no owner `activatable`: whether D-Bus lists the name among those it can start a program for, or not read. Written twice when the instrument started the portal: The state as found, and the state afterwards. The health summary reads `activatable` to tell a portal nobody has called yet, which it gives as not examined, from one nothing would start, which is absent; a record without the member decides neither. |
| `frontend_activation` | An `op`, written only with `--wake-portal` or `--wake-services` when the portal was not running: `bus_name`, `method` (`org.freedesktop.DBus.StartServiceByName`), `requested_by` (which names the flag that was given), and `result` (`started` or `already_running`, or not read with the reason the request failed). Its stamps are `requested` and `answered`, both on `instrument_arrival`. It stands between the two `frontend` records. |
| `interface` | `interface`, and for an `org.freedesktop.portal.` interface its `version` property (or not read). One record per interface the portal object exports. |
| `interfaces` | Written in the place of the `interface` records when the introspection could not be read. The payload is the not-read marker itself. |
| `properties` | `interface` and `properties`, a map of every property as read (or not read). Written for RemoteDesktop, ScreenCast and InputCapture where exported. `bitmasks` is present when the interface has a bitmask property that was read as an unsigned 32-bit number: A map from the property's name to its `raw` number with the `names` of the bits that are set. The four are `AvailableSourceTypes` (`monitor`, `window`, `virtual`) and `AvailableCursorModes` (`hidden`, `embedded`, `metadata`) of ScreenCast, `AvailableDeviceTypes` of RemoteDesktop and `SupportedCapabilities` of InputCapture (both `keyboard`, `pointer`, `touchscreen`). `properties` holds each of them as read, whatever `bitmasks` says. |
| `backend` | `source` is `bus_name` or `portal_file`. For a bus name: `bus_name`, `owner`. For a `.portal` file: `path` and the keys of its `[portal]` group under their own names (`DBusName`, `Interfaces`, `UseIn`), or `contents` not read. |
| `NameOwnerChanged` | An `event`: `name`, `old_owner`, `new_owner`, as the signal sent them. An empty owner is the bus saying "none". Only with `portal probe`. |

### `remote-desktop-interface`

Runs when the session bus is there. Function `session`. Snapshots with one `observed` stamp. It reads what
the session bus shows of the draft interface `org.freedesktop.RemoteDesktop1` and calls no method of it;
`remote-desktop-interface.md` says what it is grounded in.

| `member` | Payload fields |
|---|---|
| `bus_name` | `bus` (`session`), `bus_name`, `named_by` (which source gives the name: The implementations read, the text of the draft, or an owned name under `org.freedesktop.RemoteDesktop1`), `has_owner`, `owner` (the connection's unique name, or `"null"`), and when there is no owner `activatable`: Whether the bus lists the name among those it can start a program for, or not read. One record per name looked up: `org.freedesktop.RemoteDesktop1`, `org.freedesktop.RemoteDesktop`, and any further owned name that starts with the first. |
| `object` | `bus_name`, `path`, and from the object's introspection document `interfaces` (the names) and `children` (the names of its child nodes), or `interfaces` not read with the reason. One record per object read: `/org/freedesktop/RemoteDesktop1` of each name that has an owner, and the objects below it, three levels and 32 objects at most. |
| `interface` | `bus_name`, `path`, `interface`, and the members as the object's own introspection document declares them: `methods` and `signals`, each a list of `name` and `args` (each with `name`, which is `"null"` when the document gives none, `type`, and `direction` when the document gives one), and `properties`, a list of `name`, `type` and `access`. One record per interface of each object, the standard `org.freedesktop.DBus.` ones included. No member comes from a table. |
| `properties` | `bus_name`, `path`, `interface`, and `properties`: A map of every property as `GetAll` returned it, or not read with the reason. Written for each interface that declares a property and is not one of the standard ones. |
| `objects_not_read` | Written only when the walk met its bound: `bus_name`, `paths` (the objects that were not read) and `reason`. |
| `session_variable` | `name` (`XDG_SESSION_DESKTOP`), `value` (or not read when the variable is not set), `source`. |
| `session_entry` | `path` of a `.desktop` file under `wayland-sessions` or `xsessions` in a data directory, `group` (`Desktop Entry`), `key` (`X-RemoteDesktop1-Supported`) and `value`: The value as the file has it, `"null"` when the key is not there, or not read with the reason. One record per file. |

### `pipewire-graph`

Runs when `pw-dump` is on `PATH`. Function `capture`. Snapshots, all stamped with the time the dump was read.

The records do not hold whether the daemon was running before `pw-dump` connected, or whether its socket is
one systemd starts it for: Where it is, the connection itself starts the daemon. A dump that failed is
therefore read as a failure and never as PipeWire being absent, and one that succeeded does not say who
started the daemon. No record of the socket or of the user's `pipewire.socket` unit is written yet.

| `member` | Payload fields |
|---|---|
| `core_version` | `version` (from `info.version` of the core object, or not read), `source`. |
| `dump_malformed` | Written only when the dump was not valid JSON as printed and was read with its keyless values left out: `parse_error` (the JSON parser's error for the output as printed, with its line and column), `repair` (what was done, in words), `skipped` (a list; each entry has `line`, `object_index`, `object_id` or not read, `object_type` when the object has one, and `text`, the value as printed, shortened past 120 characters) and `objects_read`. |
| The object's own type, for example `PipeWire:Interface:Node` | The object exactly as `pw-dump` printed it: `id`, `type`, `version`, `permissions`, `info`, and whatever else it has. One record per object, with an `object` resource. |

### `pipewire-profiler`

Runs when `pw-profiler` is on `PATH`. Function `capture`. One `event` per object the profiler prints.
Its outcome is `not_available` when the profiler's usage lists no `-J` option, as with PipeWire 1.0.5; the
detail gives the PipeWire version the profiler reports.

| `member` | Payload fields |
|---|---|
| `profiler.info`, `profiler.clock`, `profiler.driver`, `profiler.follower` | The object exactly as printed. `profiler.entry` is an object with no type. |

Stamps: One per time field the object holds, of `prev`, `signal`, `awake`, `finish`, `nsec` and `next_nsec`,
on `kernel_monotonic`, with the field's name as the role. A field that reads zero is the profiler's "not
set" and gets no stamp. `instrument_arrival_ns` says only when the text left the pipe. Driver and follower
records have a `node` resource.

### `ext-image-copy`

Runs when the Wayland socket is there, in a build with the `capture` feature. Function `capture`.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `wl_output.name`, `wl_output.description` | event | `name` or `description` | `observed` |
| `create_source` | op | `source`, which is `output` or `toplevel`. For an output: `output_global`, `output_name` (or not read). For a window (`--window`): `toplevel`, its place among the toplevels listed; `asked_for`, what the command line named; and `title`, `app_id` and `identifier` as the toplevel's handle sent them, each not read where it sent none | `requested` |
| `toplevel` | event | None: A toplevel the list announced. Only with `--window` | `observed` |
| `toplevel.title`, `toplevel.app_id`, `toplevel.identifier` | event | `title`, `app_id` or `identifier`, as the handle sent it | `observed` |
| `toplevel.done`, `toplevel.closed`, `toplevel_list.finished` | event | none | `observed` |
| `create_cursor_session` | op | None: The session of the cursor's image over the source was asked for (`--cursor`) | `requested` |
| `cursor_session_not_opened` | snapshot | `reason`: The seat has no pointer, or the compositor advertises no seat | `observed` |
| `cursor.enter`, `cursor.leave` | event | None: The cursor came onto the source, or left it | `observed` |
| `cursor.position`, `cursor.hotspot` | event | `x`, `y`: Where the cursor is, in the source's coordinates, and where its hotspot is, in its image's | `observed` |
| `cursor_frames_not_requested` | snapshot | `reason`: Why no frame of the cursor is asked for, written once: The session named no constraints yet, named a buffer of no size, was stopped, or failed three frames one after the other | `observed` |
| `buffer_size` | event | `width`, `height` | `observed` |
| `shm_format` | event | `format` | `observed` |
| `dmabuf_device` | event | `device`, bytes | `observed` |
| `dmabuf_format` | event | `fourcc`, `modifiers` | `observed` |
| `done`, `stopped` | event | none | `observed` |
| `create_buffer` | op | `buffer_kind`, `width`, `height`, `stride`, `format`, `size` (see "The buffer the instrument makes" below), and for a DMA-BUF the members of its own listed there | `requested` |
| `linux_dmabuf_params.failed` | event | None: The compositor answered the parameters of a DMA-BUF the instrument made with `failed` (`--buffers dmabuf`) | `observed` |
| `buffer_not_made` | snapshot | `buffer_kind`, `step`, `fault_kind`, `reason`, and what was known by then (see "The buffer the instrument makes" below) | `observed` |
| `capture` | op | `buffer_kind`: The kind of the buffer attached for the frame. `damage_buffer`: Whether the request declared the whole buffer damaged, which the instrument does for the first frame into a buffer and for no other, since it never writes into its buffer; absent in a capture of a build before this member, which declared it with every frame | `requested` |
| `transform` | event | `transform` | `observed` |
| `damage` | event | `x`, `y`, `width`, `height` | `observed` |
| `presentation_time` | event | `tv_sec_hi`, `tv_sec_lo`, `tv_nsec` | `presentation`, on `compositor_monotonic` |
| `ready` | event | none | `observed` |
| `failed` | event | `reason` | `observed` |

The records of one frame, from `capture` to `ready` or `failed`, share a `batch_ref`: The frame's serial.
Session records have a `session` resource and output records an `output` resource.

A capture has one source at a time. `create_source` comes just before the source's frames, so a frame is of
the output named by the last `create_source` before its `capture`. `dsisee observe` captures every output,
one after the other, and a frame's serial goes on counting from one output to the next. Between the last
frame of one output and the first of the next lies the making of a new session, so the interval between
ready events across that change is no interval between frames, and it is in `ready_interval` all the same.

The cursor's own session (`--cursor`) is a second stream of frames through the same interface. Its members
are the source's with `cursor.` in front: `cursor.buffer_size`, `cursor.shm_format`, `cursor.done`,
`cursor.create_buffer`, `cursor.capture`, `cursor.damage`, `cursor.ready`, `cursor.failed`,
`cursor.buffer_not_made`, `cursor.linux_dmabuf_params.failed` and the rest. Its buffers are of the kind
`--buffers` names, as the source's are.
Its frames have serials of their own, counted from zero, a `cursor_frame` resource, and the session
correlation 1 where the source's is 0. A reader that wants the source's frames takes the members with no
such prefix, and never pairs a `batch_ref` across the two.

Each `cursor.ready` is followed by `cursor.image`, a derived record in the frame's batch: `length`, the
bytes of the instrument's buffer for the cursor (stride times height), and `fnv1a_64`, their FNV-1a hash
over 64 bits as sixteen hexadecimal digits, with the stamps `read_started` and `observed`. The bytes are
read back from the instrument's own `wl_shm` pool through the file behind it, or, for a DMA-BUF, through
libgbm's own read-only mapping, every row at the mapping's stride (and not read with `--no-dmabuf-map`, or
where libgbm refused, with the reason), and none is kept. A capture of a build before 2026-12-04 copied a
linear DMA-BUF's through the helper crate. The hash
is no digest: It says whether a frame holds the bytes of the frame before, which is how a reader tells
a compositor that makes a cursor frame ready when the image changes from one that answers every request.
A buffer of more than 1024 by 1024 pixels of four bytes is not read, and a read that failed is said:
Both members are then not read, with the reason. A capture from before 2026-11-28 has no such record.

A toplevel's records carry a `toplevel` resource whose `id` is the toplevel's place among those the list
announced. Window titles are what other programs show, and are in the capture as sent. `dsitell bundle`
and `dsitell scrub` replace them (`<title-ID>`), and the application identifiers too when asked
(`--redact-app-ids`, `<app-id-ID>`); the toolkit's own two windows and a window's identifier are left.

With `--read-markers` it also writes `pixel_reading`, and a `marker_read` in the batch of each frame that
ended with `ready`, after that record. See "What a capture read of its buffers' pixels" above.

### `wlr-screencopy`

Runs when the Wayland socket is there, in a build with the `capture` feature. Function `capture`. The
protocol is `zwlr_screencopy_manager_v1`, which wlroots compositors offer; Sway 1.9 offers it and no
ext-image-copy-capture. Its outcome is `not_available` where the compositor does not advertise it.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `wl_output.name`, `wl_output.description` | event | `name` or `description` | `observed` |
| `capture_output` | op | `output_global`, `output_name` (or not read), `overlay_cursor` | `requested` |
| `buffer` | event | `format`, `width`, `height`, `stride` | `observed` |
| `linux_dmabuf` | event | `fourcc`, `width`, `height` | `observed` |
| `buffer_done` | event | none | `observed` |
| `create_buffer` | op | `buffer_kind`, `width`, `height`, `stride`, `format`, `size` (see "The buffer the instrument makes" below) | `requested` |
| `copy`, `copy_with_damage` | op | `buffer_kind`: The kind of the buffer the request names | `requested` |
| `flags` | event | `flags` | `observed` |
| `damage` | event | `x`, `y`, `width`, `height`, unsigned | `observed` |
| `ready` | event | `tv_sec_hi`, `tv_sec_lo`, `tv_nsec` | `observed`, and `presentation` on `compositor_monotonic` |
| `failed` | event | none | `observed` |

The protocol has no session. Each frame is asked for with `capture_output`, the compositor then describes
the buffer it wants (`buffer`, and from version 3 `linux_dmabuf` and `buffer_done`), and the instrument
sends the copy request. The first frame is asked for with `copy`, which is answered at once. Later frames
are asked for with `copy_with_damage` where the manager is version 2 or later: The compositor then waits
until the output has changed, and sends `damage`. `create_buffer` is written when a buffer is made, which is
once unless the compositor asks for a different one.

The records of one frame, from `capture_output` to `ready` or `failed`, share a `batch_ref`: The frame's
serial. `create_buffer` belongs to no frame. A frame's presentation time is carried by its `ready` event, so
that record has two stamps on two clocks. A `ready` event whose time is all zeros gets no `presentation`
stamp; the three fields are kept as sent. `failed` carries no reason, because the protocol sends none.

#### The buffer the instrument makes

On these two routes, `ext-image-copy` and `wlr-screencopy`, the buffer a frame is copied into is one the
instrument made, so the capture says what it is. (On the portal route the producer makes the buffers,
and each `buffer` record there names the type of its data blocks.)

| Field | Type | Meaning |
|---|---|---|
| `buffer_kind` | string | What the buffer is. `shm`: A `wl_buffer` of a `wl_shm` pool over a file of the instrument's own. `dmabuf`: A DMA-BUF the instrument allocated through libgbm and handed over through `zwp_linux_dmabuf_v1` (`--buffers dmabuf`, on `ext-image-copy` only). |
| `format` | string | The buffer's pixel format by its `wl_shm` name. For `dmabuf` the format is the same pixels as that `wl_shm` format, whose DRM code is in `drm_format`. |
| `width`, `height` | u32 | In pixels. |
| `stride` | u32 | The bytes of one row. For `dmabuf`, the first plane's. |
| `size` | u64 | The bytes the buffer was made over. For `shm`, the size of the pool. A DMA-BUF's record has none, since libgbm does not say it. |

A `dmabuf` buffer's `create_buffer` also has:

| Field | Type | Meaning |
|---|---|---|
| `drm_format` | map | `fourcc`, the DRM fourcc as a number, and `code`, its four characters (`XR24`). |
| `format_chosen_because` | string | Why that format: The one the shared-memory buffer would have, when the session offers it as a DMA-BUF too; else the first of its shared-memory formats it offers as one; else, where no format is offered both ways, the first format it offers as a DMA-BUF of the four 8-bit RGB formats the marker reader knows (`XR24`, `AR24`, `XB24`, `AB24`), whose channels may then be in another order than those of a shared-memory capture of the same session. A session that offers none of those four as a DMA-BUF makes no buffer, and the step is `format`. |
| `modifiers_offered` | list of u64 | Every modifier the session's `dmabuf_format` events offered for the format, which are the modifiers libgbm was given and no others. |
| `modifier` | map | The modifier libgbm chose, as `raw`, `hex`, `vendor` (the vendor byte, with the kernel's name for the vendor) and `value`, and `name` for `DRM_FORMAT_MOD_LINEAR` and `DRM_FORMAT_MOD_INVALID`. No vendor's name for a layout is written. |
| `planes` | list of maps | Each plane's `plane`, `offset` and `stride`, as handed to the compositor. |
| `device` | u64 | The `dev_t` the session's `dmabuf_device` named, read in the machine's byte order. |
| `device_major`, `device_minor` | u32 | Its two numbers. |
| `render_node` | string | The node it was allocated on. |
| `render_node_found` | string | How: The node under `/dev/dri` whose `st_rdev` is the number, or, where the number is a primary node's, the render node that sysfs links to the same device. |
| `gbm_backend` | string | The name libgbm gives its backend on the node. |
| `allocated_with` | string | How libgbm was asked for the buffer. `modifiers`: Given the modifiers offered for the format. `implicit`: With no modifier, because the implicit modifier (`INVALID`) was the only one offered, a list libgbm refuses; the buffer's layout is then the driver's own, and `modifier` is `INVALID`, which is what the compositor is told. |
| `modifier_libgbm_reported` | map | Only with `allocated_with` `implicit`: The modifier libgbm reports for the buffer, described as `modifier` is. It is not what the compositor was told, and a reader should not take it for the layout the compositor uses. |
| `linux_dmabuf_version` | u32 | The version `zwp_linux_dmabuf_v1` was bound at. |

A buffer that is not made is a `buffer_not_made` record (`cursor.buffer_not_made` for the cursor's
session), and the dissector ends with its fault: Nothing falls back to shared memory. Its fields are
`buffer_kind`, `step`, `fault_kind` (`not_available`, `refused`, `failed` or `timed_out`, the fault's
kind, by which the command's outcome is decided), `reason` (the fault's words), and what was known by
then of `device`, `modifiers_offered`, `render_node` and `modifier`. The steps:

| `step` | What did not happen |
|---|---|
| `linux_dmabuf` | `zwp_linux_dmabuf_v1` at version 2 or above could not be bound. |
| `device` | The session named no device, or one that is not eight bytes. |
| `format` | No format is offered both in shared memory and as a DMA-BUF. |
| `render_node` | No node under `/dev/dri` has the number, or the number is a primary node's and no render node of its device is there. |
| `gbm_device` | The node could not be opened read and write (`refused` for want of rights), or libgbm made no device on it. |
| `allocation` | libgbm allocated no buffer with those modifiers, or exported no descriptor of a plane. |
| `compositor` | The compositor answered the parameters with `failed` (after `linux_dmabuf_params.failed`), or ended the connection with a protocol error (`refused`, with the error's interface, code and message). This is the finding `CAP-014`. |

`create_buffer` holds all of them. The request a buffer is attached with (`capture`, `cursor.capture`,
`copy`, `copy_with_damage`) holds `buffer_kind` alone, so each frame says which kind of buffer it was
copied into without a reader going back to the buffer's record.

Every one of these members is optional to a reader. A capture written before `buffer_kind` and `size`
existed (release 0.4.2 and earlier) holds neither, and a reader then says nothing of the kind: It is not
supplied from what a release is known to have made. A member a kind does not have is left out and never
filled in, and a kind may have members of its own beside these.

With `--read-markers` it also writes `pixel_reading`, and a `marker_read` in the batch of each frame that
ended with `ready`, after that record. See "What a capture read of its buffers' pixels" above.

### `portal-screencast`

Runs when the session bus is there, in a build with the `capture` feature, and only with `--allow-dialogs`
(or, from the `capture` commands, with `--route portal`): It shows the dialog in which a person chooses
what is shared. Function `capture`. This is screen capture as GNOME and KDE offer it: A ScreenCast portal
session, and the PipeWire stream it hands out.

The portal session, which every build with the feature records:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `frontend_before` | snapshot, or op when a start was asked for | How the portal was found before the session's first call: `bus_name`, `had_owner` (or why it was not read), `start_requested`. When the portal was not running the dissector asks D-Bus to start it, and the record also holds `method` (`org.freedesktop.DBus.StartServiceByName`), `requested_by` and `result` (`started`, `already_running`, or why it failed) | `observed`: When the owner was asked for. With a start, `requested` and `answered` too |
| `portal_activate_portal` | op | Written only when the portal was not running: The start the dissector asked D-Bus for, as a step of its own before `portal_connect_portal`. `phase` (`activate_portal`), `awaits_person` (false) | `phase_start` and `phase_end` |
| `portal_connect_portal`, `portal_create_session`, `portal_select_sources`, `portal_start`, `portal_open_pipewire_remote` | op | `phase` (the name without `portal_`), `awaits_person` | `phase_start` and `phase_end` |
| `screen_cast_version` | snapshot | `version` | `observed` |
| `sources_requested` | op | What `SelectSources` was sent: `types` (a bitmask of `monitor`, `window`, `virtual`), `cursor_mode` (one of `hidden`, `embedded`, `metadata`), `multiple`, and `session` (`screen_cast` or `remote_desktop`; a capture written before the field existed has none and is of a `ScreenCast` session). On a `ScreenCast` session also what was asked about persistence: `persist_mode` (`do_not_persist`, `while_running` or `until_revoked`), `restore_token_sent`, and `restore_token` when one was sent, which is its `length` in bytes and its `sha256` and never its text. On a `RemoteDesktop` session those three are in `devices_requested`, since the portal takes them only with `SelectDevices` there | `requested`, when the request went out |
| `source_types_available` | snapshot | Written when `virtual` was among the types asked for: `types`, the portal's `AvailableSourceTypes` as a bitmask, or not read with the reason | `observed` |
| `portal_read_available_source_types`, `portal_connect_remote_desktop`, `portal_select_devices` | op | Steps only some sessions have: The property read above, and on a `RemoteDesktop` session the second proxy and `SelectDevices`. `phase`, `awaits_person` | `phase_start` and `phase_end` |
| `remote_desktop_version` | snapshot | On a `RemoteDesktop` session: `version` of that interface | `observed` |
| `devices_requested` | op | On a `RemoteDesktop` session, what `SelectDevices` was sent: `types` (a bitmask of `keyboard`, `pointer`, `touchscreen`), `persist_mode`, `restore_token_sent`, and `restore_token` (`length`, `sha256`) when one was sent | `requested` |
| `devices_selected` | snapshot | On a `RemoteDesktop` session, the devices `Start` answered with, as a bitmask, and `connect_to_eis`, not read: This dissector does not call it | `observed`, when `Start` answered |
| `restore_token_issued` | snapshot | Written when the session asked anything about persistence, after `portal_start`: `issued` (whether `Start` answered with a token), `restore_token` (`length`, `sha256`), `same_as_sent` when one was sent, and `stored`: True when the token was written to the file named with `--restore-token`, or not read with the reason when it was not | `observed`, when `Start` answered |
| `stream` | snapshot | `node_id`, the PipeWire node, then each property the portal sent, under the portal's name: `id`, `position` (`x`, `y`), `size` (`width`, `height`), `source_type` (a bitmask), `mapping_id`, `pipewire_serial`. A property the portal left out is absent | `observed`, when `Start` answered |
| `pipewire_remote` | snapshot | `fd`, an `opaque_res` of kind `live_handle`: The connection `OpenPipeWireRemote` answered with was received | `observed` |
| `presentation_clock` | snapshot | `clock_id`: The POSIX clock id the compositor of the session's display names for its presentation times (`wp_presentation`'s `clock_id` event), or not read with the reason (no display, no `wp_presentation`, no answer). Written once, after `pipewire_remote`, from a connection to the display of the instrument's own environment that is made, read and closed; the portal does not say which compositor produced the stream. A capture of an earlier build has none | `observed` |
| `start_listed_no_stream` | snapshot | Written when `Start` answered as a success with no stream, which is what a dialog accepted with nothing selected gets on KDE Plasma 6.8.2: `streams` (0) and `pipewire_remote`, not read with the reason, since `OpenPipeWireRemote` is not called for a session with nothing to read. The dissector then ends as `failed`, with these records | `observed` |
| `pipewire_stream` | snapshot | `node_id`, and `buffers`, not read with the reason. Written for each stream whose buffers were not read | `observed` |
| `closed_signal_watch` | snapshot | `watching`, not read with the reason. Written only by a build that reads the stream, when the portal session's `Closed` signal could not be subscribed to; the stream is read without it | `observed` |
| `session_close` | snapshot | `closed`, not read with the reason. Written only when the session's `Close` went wrong; the session then stays open until the instrument leaves the bus | `observed` |
| `session_fault` | snapshot | Written only when the session was not opened, as the last record: The fault of the step that failed. `kind` (`not_available`, `refused`, `failed` or `timed_out`), `message`, and `bus_error` when a D-Bus peer answered the call with an error: `name` (for example `org.freedesktop.DBus.Error.Failed`) and `message`, the peer's own words, the second absent when the reply carried none. The records before it are the session as far as it got | `observed` |

`portal_start` is the step that waits for a person, and is the one with `awaits_person` true. Its length
measures the person and not the stack. Unless the command was given `--persist` or `--restore-token`, no
restore token is sent and `persist_mode` asks for none back, so the dialog is part of the session. With a
token sent the portal may answer `Start` without asking anybody. The step is the same step and is still
marked `awaits_person`, since the instrument cannot see whether a dialog was shown: That is judged
afterward, by `dsitell`, from the step's length (see `restore_token_issued` above and the findings
`PORTAL-009` and `PORTAL-010`). No capture holds a token's text. The records are in the order things happened: `sources_requested`
stands before the step it belongs to, and the `stream` records after `portal_start`. `stream`,
`pipewire_stream` and every record of the PipeWire stream have a `stream` resource whose `id` is the node.

Only the six stream properties named above are recorded. The portal library the instrument uses does not
hand on a property outside them.

A build without the `pipewire` feature has no PipeWire client and stops there: It writes `pipewire_stream`
for each stream, ends the session by calling its `Close`, and the capture holds no record of the stream
itself. The client links libpipewire, which is why it is a feature of its own. A build with the feature
reads each stream and writes the records below, then ends the session the same way. It writes
`pipewire_stream` only for a stream it could not read, with why: The remote or the stream could not be
connected to. `dsitell` reads the records below in every build, and the fixtures under
`tests/fixtures/captures/` hold them.

The PipeWire stream:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `stream_connect` | op | `node_id`; `accepted_formats`: Each format the instrument said it accepts, as a parsed parameter; and `modifiers`: `asked` (what `--modifiers` said: `auto`, `linear`, `all` or `list`), `asked_list` (for a list, each modifier named), `offered` (for each pixel format offered as a DMA-BUF, `format` and its `modifiers` in the order sent, the first being the default of the choice), and `note` when what was offered is not what was asked for, with why | `requested` |
| `node_param` | event | A parameter the node enumerates: `id` (the parameter's kind, `EnumFormat` for a format the compositor offers), `index`, `param` (the parsed parameter), and, for a format with a `modifier` property, `modifiers`: Each modifier it lists, once and in the order listed | `observed` |
| `state_changed` | event | `old`, `new` (PipeWire's names: `error`, `unconnected`, `connecting`, `paused`, `streaming`), and `error` when PipeWire gave one | `observed` |
| `param_changed` | event | `id`, and `param`: The parsed parameter, or `"null"` when the parameter was cleared. With `id` `Format` this is the format that was chosen. It is the negotiated object and not the bare one a producer offers: Each property both sides named is a Choice whose kind is `None`, with the value as the first of its `values`; a property one side alone named is the bare value | `observed` |
| `stream_update_params` | op | `params`: The parameters the instrument answered a chosen format with, each parsed, and `error` when PipeWire did not take them | `requested` |
| `buffer` | event | `datas` and `metas`, below | `observed`, and `pts` on `compositor_monotonic` |
| `stream_closed` | event | `how`, and `detail` when there is one. The stream ending by something other than the window running out | `observed` |
| `buffers_released` | event | Written when a read that was asked to hold buffers (`--hold-buffers`) gives them back, once: `held` (how many), `asked` (the count asked for, or `all`), `hold_for_ms`, `held_for_ns` (from the arrival of the first held buffer to the release), `none_arrived_for_ns` (from the arrival of the last held buffer to the release: How long the producer sent nothing that the consumer could take), `returned_meanwhile` (buffers that came while others were held and went back at once, since the count was reached), and `why` (`hold_time_over` or `read_ended`). The resource is the stream of the first buffer held. Every buffer held has its own `buffer` record as any other, stamped when it was dequeued and described before it was kept. A capture of a build before `--hold-buffers` has none, and no reader of one needs it |
| `core_error` | event | The `error` event of the PipeWire core: `id` (the proxy the error is about; 0 is the core, which is the connection), `seq`, `res` (a negative errno) and `message`. It has no `stream` resource | `observed` |

What the instrument sends is in the capture as sent. Unless it was asked to read markers it imports no
buffer and reads no pixel, so it has no preference of its own, and what the compositor picks is the
observation. The order of `accepted_formats` is the order of preference, as PipeWire reads it:

- Four pixel formats, `BGRx`, `BGRA`, `RGBx` and `RGBA`, each first with a `modifier` property, which is
  how a consumer says it takes DMA-BUFs, and then all four again without one, which is how it says it
  takes memory. Eight parameters in all. `--pixel-formats` names other formats and another order (`RGBx,BGRx`
  offers those two, each as a DMA-BUF format and again as a memory format, the first named first), from the
  eight 8-bit RGB formats `RGBx`, `BGRx`, `xRGB`, `xBGR`, `RGBA`, `BGRA`, `ARGB` and `ABGR`; a producer
  that picks the consumer's first of the formats both sides name then picks that one. The `accepted` list of
  `stream_connect` holds what was offered, in order. Left alone, it is the four above, byte for byte.
- The `modifier` property is a choice between `DRM_FORMAT_MOD_INVALID` (`0x00ffffffffffffff`, the implicit
  modifier) and `DRM_FORMAT_MOD_LINEAR` (0), flagged `MANDATORY` and `DONT_FIXATE`. The instrument has no
  graphics stack to ask which modifiers it could import, and these two need no such knowledge. A
  compositor whose driver hands out only other modifiers therefore picks a memory format here. Its own
  list is in the `node_param` records. That is the offer of `--modifiers auto`, the default, and is what
  every capture before the option offered.
- `--modifiers linear` offers the linear modifier alone, and a list (`--modifiers 0x100000000000009,0`)
  exactly the modifiers named, each with all four pixel formats. `--modifiers all` offers back what the
  node lists: The stream is connected only after the node has answered with its `EnumFormat` parameters,
  so those `node_param` records come before `stream_connect`, and each of the four pixel formats the node
  lists with modifiers is offered as a DMA-BUF with exactly those modifiers, in the node's order. A
  format the node lists with none is offered as memory only. The four memory formats follow in every
  case. When the node's formats could not be read first, the default offer is sent and `note` says so;
  when the node lists no modifier, the node's formats are read once more 100 ms later, before the stream
  is connected, and what that showed is in `note` (it listed none either time, so memory formats alone
  are sent, or it listed them the second time and they are offered). `dsisee capture observe` then says
  that `--modifiers all` found no modifier on the node, and `dsitell health` says it on the portal route.
- Any `size` from 1x1 to 16384x16384, a `framerate` of 0/1 (variable), and a `maxFramerate` from 1/1 to
  1000/1.
- `stream_update_params` holds six parameters: `Buffers` with a `dataType` of `MemPtr`, `MemFd` and
  `DmaBuf`, and one `Meta` each for `Header`, `VideoCrop`, `VideoDamage` (up to 16 regions), `Cursor` (a
  bitmap of up to 1024 pixels a side) and `VideoTransform`. A producer attaches only the metadata both
  sides named, so a block missing from `metas` is one the producer did not offer.

The stream is connected with `AUTOCONNECT` and without `MAP_BUFFERS`: No buffer is mapped into the
instrument's process. Each buffer goes back to the producer inside the `process` event it was dequeued in,
as soon as its description has been copied, so the instrument holds none of the producer's buffers. The
client's threads are part of the instrument's process, and their CPU time is in `instrument.process_cpu_ns`.

With `--read-markers` two things change, and both are in the capture. The stream is connected with
`MAP_BUFFERS` as well, so the client library maps the buffers it can, and after each `buffer` record comes
a `marker_read` record with that buffer's `batch_ref` and the stream's resource: What was read of the
first data block where the library mapped it, or `not_read` with the reason where it did not. Its `memory`
names the data block's type, whether the library mapped it, and for a `DmaBuf` the data flags its producer
set, whether they name it `MAPPABLE`, and the layout the stream's format names.

A DMA-BUF is read in two cases, and `read_path` says which:

| The buffer | Read through | `read_path` |
|---|---|---|
| The library mapped it, which it does when the producer set the `MAPPABLE` data flag and for no other DMA-BUF, and the stream's format is not fixed on a modifier other than `DRM_FORMAT_MOD_LINEAR` | The library's mapping, in place, without `DMA_BUF_IOCTL_SYNC` around the read, which `memory` says | `mapping of the PipeWire client library` |
| The library did not map it, and the stream's format is fixed on `DRM_FORMAT_MOD_LINEAR` (`0x0`) | The helper crate: `mmap` of the buffer, read-only and shared, a `DMA_BUF_IOCTL_SYNC` that starts a read, a copy of the rows asked for, a `DMA_BUF_IOCTL_SYNC` that ends the read, and `munmap` | `helper mmap, read-only, synced` |

Every other DMA-BUF is `not_read`. One the library did not map, of a format that names no modifier but
the implicit one, has a layout that is the driver's own, and its `reason` begins `DMA-BUF not mappable`
as it did before the helper existed. A buffer in a tiled or otherwise non-linear layout is never read as
pixels, mapped or not: Its `reason` is `modifier <number> is not linear`. A step of the helper that was
refused (the number is no descriptor, the descriptor is no DMA-BUF, a DMA-BUF smaller than its data block
reported, one that no longer names what it named when it was lent, a size that does not fit the buffer,
`mmap`, either sync, `munmap`)
is `not_read` too, with the helper's words as the `reason` and the path it was tried through as
`read_path`; a refused sync is an error at either end, and the rows are not used. `--no-dmabuf-map` turns
the helper off, which gives what a capture said before there was one, word for word.

The helper is `crates/lamco-dmabuf-read`, the one crate of the repository with `unsafe` code, and is in a
build with the `pipewire` feature only. The main package forbids `unsafe` as before. The helper takes the
number the data block gives with the size the block reports, examines it, and lends the descriptor to a
closure of the stream reader for the length of one copy, as a value that can only have rows copied from
it. It duplicates and closes nothing, and holds the descriptor to being a DMA-BUF (by the type of the
file system it is of), to being no smaller than the size reported, and to being as large as the plane
before it maps.

What the helper checks of the number a data block gives for its descriptor, and what it cannot. Checked
at each copy: The number is an open descriptor; it is of the kernel's `dmabuf` file system; the buffer is
no smaller than the size its data block reported (`maxsize`, where that is not zero) and than the plane to
be read; and it still names the inode and size it named when it was lent. Not checked, since nothing a
safe caller is offered could check it:

1. That the number is the descriptor of the very data block it was read beside. A wrong number that is
   another DMA-BUF of the process, at least as large as the size reported and as the plane, is read, and
   rows of that other buffer are copied. A data block reports no inode to hold the descriptor to, and one
   that reports a size of zero is held to the plane alone.
2. That the descriptor stays open while it is lent. That rests on the client library closing a buffer's
   descriptor only on the loop's thread, which is the thread of the `process` event, inside which the
   helper is called. A number closed and opened anew by another thread is noticed at the next copy
   unless it then names a DMA-BUF of the same inode number and size, or the reuse happens between the
   helper's second `fstat` and its `mmap`.
3. That the plane's offset and stride are where the pixels are. They are the stream's description of the
   buffer, held to the buffer's size and not to its contents.

A wrong number cannot be written through, duplicated or closed, and no descriptor leaves the helper: The
main package gets rows, or a refusal, and nothing else.

 What it hands back is a copy of the rows, which is searched and dropped: The whole
buffer until a marker was found, and from then on the rows the last marker was in, which `bytes_copied`
gives. `--modifiers linear` asks the compositor for the layout that is read, and `--memory-buffers` for
memory that the library always maps. The search runs inside the `process` event, after the buffer's
arrival was stamped and before the buffer goes back, so the producer waits for a buffer that long. A
`pixel_reading` record is written before the streams are read, also by a build that has no client; its
`memory` says whether the helper may map. With `--memory-buffers` the
offer is the four pixel formats without a `modifier` property, four parameters in all, and the `dataType`
of `stream_update_params` is `MemPtr` and `MemFd` with no `DmaBuf`. That asks the compositor for another
path than the one a consumer of DMA-BUFs gets, and `stream_connect` holds which was asked for.

**The cursor as metadata.** A session asked for the cursor mode `metadata` has the cursor beside the
frames, in the `Cursor` block of a buffer's `metas`, and a buffer that brings only a new position has a
first chunk of no bytes. The dissector records the block of every buffer as it came. A cursor's image is
hashed, and only then: In a stream of a session that asked for that mode, and when the bitmap's size,
stride and offsets place the whole image inside the cursor metadata the instrument asked for at most,
which is the two structures and 1024 by 1024 pixels of four bytes (4,194,352 bytes). The client library
hands the image out as a slice whose length it works out from what the producer wrote, and it does not
give the size of the metadata block, so the instrument holds the producer's numbers to its own request
before it asks for the slice. Where the image is not hashed, `image` is not read, with the reason: The
mode was not asked for, the bitmap has no pixels (a size of 0 by 0), its stride holds no row of its
width, or its numbers reach past that bound. The hashing happens inside the `process`
event, before the buffer goes back, and `image_hashed_in_ns` is its cost. Counting the changes is the
lens's (`dsitell timing`, the `cursor` member of a `capture probe` summary): The dissector compares
nothing.

**Modifiers.** A DRM format modifier is a 64-bit number, and SPA carries it as a signed Long, which is how
the parsed parameters hold it. Beside them, `stream_connect`, `node_param` and `param_changed` describe
each modifier as a map:

| Member | Meaning |
|---|---|
| `raw` | The modifier, unsigned. |
| `hex` | The same in hexadecimal, as in `0x100000000000009`. |
| `vendor` | The top eight bits: `raw`, and `name` where the kernel's `drm_fourcc.h` names the vendor (`NONE`, `INTEL`, `AMD`, `NVIDIA`, `SAMSUNG`, `QCOM`, `VIVANTE`, `BROADCOM`, `ARM`, `ALLWINNER`, `AMLOGIC`, `MTK`, `APPLE`). |
| `value` | The other 56 bits, which are the vendor's own. |
| `name` | Present for two modifiers only: `DRM_FORMAT_MOD_LINEAR` (0) and `DRM_FORMAT_MOD_INVALID` (`0xffffffffffffff`, the implicit modifier). A vendor's own layouts are not named. |

A `param_changed` record of a `Format` that has a `modifier` property also has `modifier`: `fixated`
(whether the property holds one value: A bare value or a Choice of kind `None`) and `values` (the value, or
each value of a choice that is still open). A producer that is offered several modifiers may first hand
the consumer a `Format` whose modifier is still a choice, fix it, and send the `Format` again, so a
capture holds one such record or two, and `fixated` says which is which.

The instrument imports no buffer. A modifier it could not import is therefore as valid an observation
as any: A buffer is mapped only when `--read-markers` asks for its pixels, and never otherwise.

The values of `how` in `stream_closed`: `stream_error` (the stream entered the `error` state; `detail` is
PipeWire's text), `stream_unconnected` (it went back to `unconnected`) and `portal_session_closed` (the
portal sent the session's `Closed` signal; `detail` is the signal's details). After the last of these the
session is not closed again, since it is gone. `core_error` with `id` 0 ends the read as well.

Reading stops when the duration is over, when every stream has delivered the buffers asked for (`--frames`,
or three under `observe`) or has ended, or when the connection reports an error. A screen that does not
change may produce one buffer and no more: Compositors send a buffer when the screen changes.

The client was built and its tests run against libpipewire 1.4.2. PipeWire 1.6.12 is the current upstream
release and has not been tried. No stream has been read on a live desktop by the tests: They cover the
parameters sent, the records, and each conversion from libpipewire's structures.

A `buffer` is one buffer dequeued in the stream's `process` event. Its `batch_ref` counts the stream's
buffers from zero. It carries two times and they stay apart: `observed` is when the instrument dequeued it,
and `pts` is the presentation time in the buffer's header metadata, on the producer's clock. Nothing says
where that clock starts counting, so no interval is computed between the two. A `pts` of zero or below is
the producer's "not set" and gets no stamp; `metas.Header.pts` keeps the number as sent.

`datas` is a list with one entry per data block (`struct spa_data`): `type` (`MemPtr`, `MemFd`, `DmaBuf`,
`MemId`, `SyncObj`), `flags` (a bitmask of `READABLE`, `WRITABLE`, `DYNAMIC`, `MAPPABLE`), `fd` (the
instrument's own descriptor number, or -1; it means nothing outside the process), `mapoffset`, `maxsize`,
and `chunk`: `offset`, `size`, `stride` (signed) and `flags` (a bitmask of `CORRUPTED`, `EMPTY`).

`metas` is a map with one entry per metadata block the buffer carries, under SPA's name for it. A block the
buffer does not have is absent.

| Key | Fields |
|---|---|
| `Header` | `flags` (a bitmask of `DISCONT`, `CORRUPTED`, `MARKER`, `HEADER`, `GAP`, `DELTA_UNIT`), `offset`, `pts` (signed), `dts_offset` (signed), `seq` |
| `VideoCrop` | `x`, `y` (signed), `width`, `height` |
| `VideoDamage` | A list of regions, each `x`, `y`, `width`, `height`. Present and empty when the buffer has the metadata and it lists no region |
| `Cursor` | `id`, `flags`, `position` (`x`, `y`), `hotspot` (`x`, `y`), `bitmap_offset`, and `bitmap` when the offset points at one: `format` (a video format), `width`, `height`, `stride`, `offset`, and `image`. The pixels are not recorded: `image` is `length` and `sha256` of the image's bytes, the rows at the stride, with `image_hashed_in_ns` beside it, what the hashing took on the instrument's clock. An `id` of 0 is SPA's "no cursor information in this buffer" |
| `VideoTransform` | The transform: `None`, `90`, `180`, `270`, `Flipped`, `Flipped90`, `Flipped180`, `Flipped270` |

A parsed parameter is a SPA POD, read from its bytes. Its types keep their width: A `Bool` is a `bool`, an
`Int` an `i32`, a `Long` an `i64` (a DRM format modifier is one), a `Float` or `Double` an `f64`, a
`String` a `str`, `Bytes` and `Bitmap` are `bytes`, an `Array` and a `Struct` are lists, `None` is
`"null"`. Beyond those:

| POD type | Recorded as |
|---|---|
| `Id` | `id`, the number, and `name` where its place gives it one: A media type, a media subtype, a video format (`BGRx`, `RGBA`, ...) or a metadata type |
| `Rectangle` | `width`, `height` |
| `Fraction` | `num`, `denom` |
| `Choice` | `choice` (`None`, `Range`, `Step`, `Enum`, `Flags`), `flags`, and `values`, in SPA's order: For `Range` the default, the minimum and the maximum; for `Enum` the default and then each alternative, so the default appears twice |
| `Object` | `object_type` (`Format`, `ParamBuffers`, `ParamMeta`, ...), `object_id` (the parameter's kind), and `properties`: A list, each with `key` (`raw`, and `name` for the keys of a Format, a ParamBuffers and a ParamMeta: `mediaType`, `mediaSubtype`, `format`, `modifier`, `size`, `framerate`, `maxFramerate`, ...), `flags` (a bitmask of `READONLY`, `HARDWARE`, `HINT_DICT`, `MANDATORY`, `DONT_FIXATE`) and `value` |
| Any other type | `pod_type` and `bytes`: The type and the body as sent |

Bytes that do not parse are recorded as not read, with the reason, in the place of the value they would
have been. The numbers behind every name are the enumerations of SPA's public headers, checked against
PipeWire 1.4.2.

#### The outputs beside a session that asked for a virtual monitor

A session whose `sources_requested` names `virtual` has a second Wayland client run beside it, from before
the session is created until after it is closed. It binds every `wl_output` and listens to the registry,
and its records are among the session's, each where its arrival time puts it:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `output_watch` | snapshot | `interface` (`wl_output`) and `outputs`: The outputs that were there before the session, each with its `global` and its `name`. `outputs` is not read, with the reason, when the session has no Wayland display or the compositor did not answer; nothing more is then written | `observed` |
| `output_appeared` | event | A `wl_output` global was announced: `global`, `interface`, `version` | `observed`, when the registry event arrived |
| `output_described` | event | At each `done` of an output that appeared: `global`, and what it sent of `name`, `description`, `width`, `height`, `refresh` (the current mode, the rate in millihertz) and `scale` | `observed` |
| `output_removed` | event | A `wl_output` global was removed: `global`, `was_there_at_start`, and `name` when it had sent one | `observed` |
| `output_watch_end` | snapshot | `appeared`, `removed` and `remaining`, each a list of `global` and `name`: The outputs that appeared, which of them were removed, and which were still there when the watch stopped. `session_closed` (whether the instrument closed the session and the portal answered), `waited_after_close_ms` and `removal_wait_ms` (3000: How long the watch goes on after the close for the outputs that appeared to be removed) | `session_closed`, when `Close` was answered, when it was; `observed` |

Each has an `output` resource whose `id` is the registry's name for the global. Only `wl_output` is
watched: What `xdg-output`, KWin's devices or Mutter's `DisplayConfig` say of the same output is in the
capture of a `dsisee output observe --duration` that ran meanwhile.

### `audio-monitor-stream`

The stream `dsisee audio stream` connects to a sink's monitor. Function `audio`, transport `pipewire`. It
is written only by a build with the `pipewire` feature; `dsitell` reads it in every build. Every record
but `node_param` and `core_error` has a `stream` resource whose id is the stream's own node in the graph,
once it has one. No record holds a sample.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `stream_connect` | op | `direction` (`input`), `target` (`default_sink` true, or `node` with what `--node` named), `properties` (the properties the stream was made with, among them `stream.capture.sink`, and `target.object` or `node.latency` when asked for), `accepted_formats` (each format the instrument said it accepts, as a parsed parameter), and two values this client does not read, each not read with the reason: `graph_position` and `stream_now` | `requested` |
| `node_param` | event | A format a sink of the graph enumerates: `node_id`, `id` (`EnumFormat`), `index`, `param`. One for each format of each node whose `media.class` is `Audio/Sink` or `Audio/Duplex`. Its resource is the `node` | `observed` |
| `state_changed` | event | `old`, `new` (PipeWire's names), and `error` when PipeWire gave one | `observed` |
| `param_changed` | event | `id`, and `param`: The parsed parameter, or `"null"` when it was cleared. With `id` `Format` this is the format the stream settled on, each property both sides named a Choice of kind `None` | `observed` |
| `stream_update_params` | op | `params`: What the instrument answered the chosen format with, which is the `Header` metadata, and `error` when PipeWire did not take it | `requested` |
| `link` | event | A link of the graph with the stream's node at one end: `link_id`, `output_node`, `input_node`, `peer_node`, and `peer_name` and `peer_media_class` where the registry had announced the node. It says which sink is listened on | `observed` |
| `buffer` | event | `datas` (each data block as for a screen cast's buffer), `metas` (`Header`, when the producer attached one), `frames` (the first block's chunk size over its stride), `first_frame` (where in the stream the buffer begins, counted in frames from zero) and `stream_time`, below. `batch_ref` is the buffer's number, from zero | `observed`; `stream_time_now` on `kernel_monotonic` when the report's `now` is above zero; `pts` on `kernel_monotonic` when the header's is |
| `detector` | derived | What the samples were searched for: `marker` (`mls-11x2`), `marker_frames` (4094), `rate` (48000), `threshold` (0.25), `expected` (the count `--expect` named, or `"null"`), and `listening`: True, or not read with why the samples were not searched (the stream settled on another rate or sample format, or on no format) | `observed` |
| `marker_detected` | derived | One for each marker found: `index` (from zero, in the order found), `marker`, `first_frame` (the marker's first frame, counted as `buffer` counts), `score` (the normalized correlation: 1 for the marker alone), `buffer` (the number of the buffer that holds that frame), `offset_in_buffer`, `buffer_frames`, `derivation` (how the time was worked out, in words), `uncertainty_ns` (one period of that buffer), `uncertainty` (in words) and that buffer's `stream_time`. When no recorded buffer holds the frame, `marker_start` is in the payload as not read, and there is no such stamp | `observed` (the arrival of the buffer that holds the frame) and `marker_start`, both on `instrument_arrival`; `stream_time_now` on `kernel_monotonic` |
| `stream_closed` | event | `how` (`stream_error`, `stream_unconnected`), and `detail` when there is one | `observed` |
| `core_error` | event | As for a screen cast's stream. It has no resource | `observed` |

`stream_time` is `struct pw_time` as `pw_stream_get_time_n` filled it when the buffer was handled: `now`
(the time of the graph cycle the report was made in, on PipeWire's clock), `rate` (`num` and `denom`: The
length of one tick as a fraction of a second), `ticks`, `delay` (in ticks; it can be negative), `queued`
(bytes), `buffered` (frames in the resampler), `queued_buffers` and `avail_buffers`. It is not read, with
PipeWire's error, when the call failed.

The `marker_start` stamp is worked out and not read: The arrival of the buffer that holds the marker's
first frame, plus that frame's offset in the buffer at 48 kHz, which takes the buffer's first frame to be
at the buffer's arrival. It is on the instrument's clock, and it is uncertain by one buffer period at
worst, which `uncertainty_ns` gives. Nothing is subtracted between `stream_time_now` or `pts` and a stamp
on the instrument's clock.

What the instrument offers is fixed and is in the capture as sent: One format, raw audio in `F32_LE` at
48000 Hz, one channel, positioned `MONO`. The stream's own converter turns the sink's format into it.

### `eis`

Runs when the session bus is there, in a build with the `eis` feature, and only with `--allow-dialogs`:
It shows a permission dialog. Function `input`.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `frontend_before` | snapshot, or op when a start was asked for | How the portal was found before the session's first call: `bus_name`, `had_owner` (or why it was not read), `start_requested`. When the portal was not running the dissector asks D-Bus to start it, and the record also holds `method` (`org.freedesktop.DBus.StartServiceByName`), `requested_by` and `result` (`started`, `already_running`, or why it failed) | `observed`: When the owner was asked for. With a start, `requested` and `answered` too |
| `portal_activate_portal` | op | Written only when the portal was not running: The start the dissector asked D-Bus for, as a step of its own before `portal_connect_portal`. `phase` (`activate_portal`), `awaits_person` (false) | `phase_start` and `phase_end` |
| `portal_connect_portal`, `portal_create_session`, `portal_select_devices`, `portal_start`, `portal_connect_to_eis`, `portal_handshake` | op | `phase` (the name without `portal_`), `awaits_person` | `phase_start` and `phase_end` |
| `remote_desktop_version` | snapshot | `version` | `observed` |
| `devices_requested` | op | What `SelectDevices` was sent, before the step: `types` (a bitmask of `keyboard`, `pointer`, `touchscreen`), `persist_mode` (`do_not_persist`, `while_running` or `until_revoked`), `restore_token_sent`, and `restore_token` when one was sent, which is its `length` in bytes and its `sha256` and never its text | `requested` |
| `restore_token_issued` | snapshot | Written when the session asked anything about persistence, after `portal_start`: `issued`, `restore_token` (`length`, `sha256`), `same_as_sent` when one was sent, and `stored`, as in `portal-screencast` | `observed`, when `Start` answered |
| `seat_added` | event | `name` when the seat has one | `observed` |
| `seat_bound` | op | `bound_capabilities` | `observed` |
| `seat_removed` | event | none | `observed` |
| `device_added` | event | `name` when it has one, `device_type`, `ei_device_version` (the version of the device's `ei_device` object; absent in a capture of a build from before 2026-12-03), `interfaces` (a map of six booleans) | `observed` |
| `device_ready_sent` | op | The instrument's own act: The `ei_device.ready` request it sent in answer to the `done` of a device whose `ei_device` version is 3 or later, which the protocol asks of a client and without which libeis does not resume the device. `name` when the device has one, `request` (`ei_device.ready`), `ei_device_version`, and `write_error` only when the write to the socket failed. Written once for such a device, after its `device_added`, with the device as its resource. Not written for a device at an earlier version, which has no such request, and not by a build from before 2026-12-03: A capture without it is one of those two and no fault | `requested`, just before the request was written, and `sent`, when the write returned |
| `device_paused` | event | `name` when it has one, `paused` | `observed` |
| `device_resumed` | event | `serial` | `observed` |
| `device_removed` | event | `name` when it has one | `observed` |
| `keyboard_modifiers` | event | none | `observed` |
| `disconnected` | event | `reason`, `explanation` | `observed` |
| `stream_closed` | event | `how` (`end_of_stream`, `stream_error` or `portal_session_closed`), `detail` (the error, or the details of the portal session's `Closed` signal) | `observed` |
| `closed_signal_watch` | snapshot | `watching`, not read with the reason. Written only when the portal session's `Closed` signal could not be subscribed to; the socket ending is still recorded | `observed` |
| `session_close` | snapshot | `closed`, not read with the reason. Written only when the session's `Close` went wrong; the session then stays open until the instrument leaves the bus | `observed` |
| `session_fault` | snapshot | Written only when the session was not opened, as the last record: The fault of the step that failed. `kind` (`not_available`, `refused`, `failed` or `timed_out`), `message`, and `bus_error` when a D-Bus peer answered the call with an error: `name` (for example `org.freedesktop.DBus.Error.Failed`) and `message`, the peer's own words, the second absent when the reply carried none. The records before it are the session as far as it got | `observed` |
| `unknown_event` | event | The event's text, as a string and not a map | `observed` |

`portal_start` is the step that waits for a person to answer the dialog, and is the one with `awaits_person`
true. Its length measures the person and not the stack.

A capture taken by a build from before 2026-11-26 holds a `stream_closed` record with `how`
`portal_session_closed` and no `detail`, about a millisecond after the handshake, whatever the desktop did.
That build took its subscription to the session's `Closed` signal for the signal and ended the session
itself. Such a record says nothing about the compositor. A build with the fix writes `portal_session_closed`
only when the signal arrived, and always with a `detail`.

### `kernel-input`

Always runs. Function `input`. It opens no device: The node is read with `stat`.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `uinput_node` | snapshot | `path` (`/dev/uinput`), `present` (or why it was not read), and when it is there `mode` (four octal digits, as text), `uid`, `gid` | `observed` |
| `instrument_user` | snapshot | Who the instrument runs as: `effective_uid`, `effective_gid`, `groups`. Not read, with the reason, when `/proc/self/status` could not be read | `observed` |
| `input_device` | snapshot | One device of `/proc/bus/input/devices`, each value as the kernel wrote it: `name`, `bus`, `vendor`, `product`, `version`, `phys`, `sysfs`, `handlers` (a list), and `virtual`, which is true when `sysfs` starts with `/devices/virtual/`. A value the kernel left empty is `"null"` | `observed` |
| `input_devices` | snapshot | Written in place of the devices when the list could not be read: `path`, and `devices` not read with the reason | `observed` |

Whether the user may open the node is not recorded, because it was not tried. `dsitell health` works it
out from the mode bits and says that access control lists were not read.

### `input-witness`

The back of `dsisee input witness`, in a build with the `input` feature. `observe` does not run it.
Function `input`. It is the watching half of the closed loop: A window, and what the compositor delivers
to it.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `placed_on_output` | event | `output`, `output_global`: The window was asked to fill the output of this name (`--output`). Written once the outputs said their names and before the window is mapped | `observed` |
| `window_requested` | event | `title`, `app_id`, `fullscreen`, `output` (the name given with `--output`, or null), `presentation_feedback` (whether the compositor offers `wp_presentation`), and with `--markers` `markers`: `emitter` (`witness`), `pattern` and `cell_px` (24, the cell size in a window with room for it) | `observed` |
| `configured` | event | One `xdg_surface.configure` the instrument acknowledged: `first` (true for the one that lets the window be shown), `width`, `height` (the size the window is drawn at) and `states`, the states of the `xdg_toplevel.configure` before it, by the protocol's names (`activated`, `maximized`, `fullscreen`, `tiled_left` and the rest); a state the protocol does not name is kept as its number | `observed` |
| `surface_enter`, `surface_leave` | event | `output_global`: The registry's name for the `wl_output` the window's surface entered or left. A compositor sends `enter` once the surface is somewhere on that output | `observed` |
| `focus_announced` | event | `announced`: True when the note of the window's keyboard focus was written under `XDG_RUNTIME_DIR/lamco-dsi-tools`, or not read with why it could not be. Written once. The note is a small JSON file (`pid`, `app_id`, `focused`, `seat_capabilities`, the names of what the seat last said it has or `null` before it has said, `touch_held`, whether the witness holds a `wl_touch`, and `at_ns`), written anew on every `keyboard_enter` and `keyboard_leave` and each time the seat says what it has, after the requests that answer it are flushed, and removed when the witness ends; `dsido <route> inject --wait-witness` reads the focus before it opens its route, and for a touch the seat before the first touch step | `observed` |
| `activation_token_requested` | event | The witness asked `xdg_activation_v1` for a token of its own: `surface` true, and `serial` not read, with the reason that a serial is of an input event and the window has had none | `observed` |
| `activation_requested` | event | The witness asked to be activated: `token_source` (`XDG_ACTIVATION_TOKEN of the environment`, or `a token asked for without an input serial`) and `token_length`. A token's text is never recorded. What the compositor did with it is in what follows: A `keyboard_enter`, or none | `observed` |
| `activation_not_requested` | event | `reason`: The compositor does not advertise `xdg_activation_v1` | `observed` |
| `focus_waited` | event | With `--wait-focus`: `arrived`, whether the keyboard focus came before the wait ended, and `limit_ms`. The wait is before the window of `--duration` and outside it | `wait_started`, `observed` |
| `focus_awaited` | event | `after_ms`: The window had not been given the keyboard focus this long after it was opened. Written once, and only then | `observed` |
| `seat_capabilities`, `seat_name` | event | `capabilities` (a bitmask of `pointer`, `keyboard`, `touch`), written each time the seat says what it has, which is when the window binds the seat and whenever a capability comes or goes, as the touch capability does with each device `dsido kernel inject` makes and removes; with it `gained` and `lost`, the names of what the seat has more and less than it said before (everything is gained the first time), which a capture from before 2026-11-28 does not hold. `name` | `observed` |
| `seat_device` | event | The witness asking its seat for a device whose capability came, or giving back the object of one whose capability went: `device` (`pointer`, `keyboard` or `touch`), `change` (`bound` or `released`) and `request`, the request that was made (`wl_seat.get_touch`, `wl_touch.release` and the like, or a sentence that begins `none:` for an object let go on a seat bound below version 3, which has no release). It follows the `seat_capabilities` record that caused it. The protocol has a compositor send no event on an object of version 5 or later that was asked for before the capability last came, so a `wl_touch` is of the time between a `bound` and the `released` after it. A capture from before 2026-11-28 holds none: That witness asked for each device the first time its seat had it and kept the object | `observed`, when the seat said what it has, and `requested`, when the request was made |
| `keymap` | event | `format`, `size`, and `fd` as a marker: The seat's keymap is a file the compositor hands over, and it is not read | `observed` |
| `keyboard_enter`, `keyboard_leave` | event | `serial`; on enter `keys_down`, how many keys were held | `observed` |
| `pointer_enter`, `pointer_leave` | event | On enter `x`, `y` in the window | `observed` |
| `key` | event | `event` (the event's number among the input events, from zero), `serial`, `key` (the kernel key code), `state` (`pressed` or `released`), `time_ms` | `time` and `observed` |
| `button` | event | `event`, `serial`, `button` (the kernel button code), `state`, `time_ms` | `time` and `observed` |
| `motion` | event | `event`, `x`, `y` in the window, `time_ms` | `time` and `observed` |
| `axis` | event | `event`, `axis` (`vertical` or `horizontal`), `value`, `time_ms` | `time` and `observed` |
| `modifiers`, `axis_discrete`, `pointer_frame` | event | The event's arguments. These are not numbered: They accompany an input event | `observed` |
| `touch_down` | event | A `wl_touch.down`, where the seat has a touch device: `event`, `serial`, `id` (the id the compositor gave the touch point, which is its own and need not be the number an injector gave it), `x`, `y` in the window, `time_ms` | `time` and `observed` |
| `touch_motion` | event | `event`, `id`, `x`, `y`, `time_ms` | `time` and `observed` |
| `touch_up` | event | `event`, `serial`, `id`, `time_ms` | `time` and `observed` |
| `touch_frame`, `touch_cancel` | event | No field: The end of a group of touch events that belong together, and the compositor taking a touch sequence away from the window. Not numbered | `observed` |
| `touch_shape`, `touch_orientation` | event | Sent by a compositor that knows a contact's shape, from version 6 of `wl_seat`: `id`, and `major` and `minor` (the contact's axes, in surface coordinates), or `orientation` (degrees). Not numbered | `observed` |
| `commit` | op | The window's answer to an event: `commit` (its number), `after_event` (the event it answers, `"null"` for the first commit, which maps the window), and with `--markers` `marker`, the counter of the screen marker the frame carries, which is the commit's number modulo 65536, or `"null"` in a window too small for one | `requested` |
| `commit_skipped` | event | An answer that could not be committed: `after_event` and `reason` (`no_free_buffer` when the compositor still held every buffer of a window that shows markers; `buffers_not_made` or `buffer_not_written`, with a `buffer` record that holds the error) | `observed` |
| `marker_not_drawn` | event | With `--markers`, once for each size at which the window is smaller than nine cells of six pixels each way: `width`, `height`, `reason` | `observed` |
| `frame_callback` | event | `commit`, `time_ms` | `time` and `observed` |
| `presentation_clock` | event | `clock_id`: The clock the compositor names for presentation times | `observed` |
| `presented` | event | `commit`, `clock_id` (or not read when the compositor named none), `refresh_ns`, `sequence`, `flags` | `presented` and `observed` |
| `discarded` | event | `commit`: The compositor says the frame was never shown | `observed` |
| `window_closed`, `witness_ended` | event | `how` (`duration_elapsed`, `window_closed`, `event_limit_reached`, or `cut_short_by_time_limit`, `cut_short_by_interrupt` or `cut_short_by_termination` when the command was ended from outside, and `cut_short_by_size_cap` or `cut_short_by_write_failure` when a long run's file ended it), `input_events` | `observed` |

`time` is the time the event carries: Milliseconds on the compositor's clock, with nothing saying where it
starts counting, so it is a `compositor_monotonic` stamp and is never subtracted from an arrival time.
`presented` is the time the compositor says the frame was shown. Its clock is `kernel_monotonic` when the
compositor named clock 1 (`CLOCK_MONOTONIC`) and `compositor_monotonic` otherwise. `dsitell` subtracts it
from an arrival, or an arrival from it, only when the `clock_id` here is the number the header of each
capture involved gives as `instrument_clock_id`. One commit is in flight
at a time, so the commit that answers an event is the first one whose `after_event` is that event or a
later one.

Whether the window could receive anything is in three kinds of record: `configured` (no first configure,
no window), `surface_enter` (the surface is on an output) and `keyboard_enter` (it has the keyboard focus).
A window that a permission dialog covered for the whole run has a `configured` and none of the other two.

### `input-capture`

The back of `dsisee input capture` and of `dsido input-capture enable`, in a build with the `eis` feature.
`observe` does not run it. Function `input`. It shows a permission dialog, and declares side effects only
when it enables the session.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `frontend_before` | snapshot, or op when a start was asked for | How the portal was found before the session's first call, as in `eis` | `observed`; with a start, `requested` and `answered` too |
| `portal_activate_portal` | op | Written only when the portal was not running: The start asked of D-Bus, as a step of its own. `phase`, `awaits_person` (false) | `phase_start` and `phase_end` |
| `portal_connect_portal`, `portal_create_session`, `portal_start`, `portal_get_zones`, `portal_set_pointer_barriers` | op | `phase`, `awaits_person`. The step a person answers is `portal_create_session` in version 1 of the interface, which has no `Start`, and `portal_start` from version 2 | `phase_start` and `phase_end` |
| `input_capture_version` | snapshot | `version` | `observed` |
| `capabilities` | snapshot | `supported` (the `SupportedCapabilities` property, or why it was not read), `requested` and `granted`, each a bitmask of `keyboard`, `pointer`, `touchscreen` | `observed` |
| `zones` | snapshot | `zone_set`, `count` | `observed` |
| `zone` | snapshot | `zone_set`, `index`, `width`, `height`, `x_offset`, `y_offset`. Resource `zone` | `observed` |
| `barrier` | op | One barrier the instrument asked for, on one edge of one zone: `id`, `zone_set`, `zone`, `edge` (`left`, `right`, `top`, `bottom`), `x1`, `y1`, `x2`, `y2`, and `accepted`, false when the portal answered it as failed. Resource `barrier` | `observed` |
| `eis_socket` | snapshot | Enabling only. `fd` as a marker that the socket of `ConnectToEIS` was received, or not read with the reason. It is held and not read | `observed` |
| `enable`, `release`, `disable` | op | Enabling only. `answer` (`ok`, or not read with the portal's error); `release` also `activation_id` | `requested` and `answered` |
| `activated` | event | Enabling only. `activation_id`, `barrier_id` (the barrier crossed, `unknown`, or `"null"`), `cursor_position` (`x`, `y`) when sent | `observed` |
| `deactivated`, `disabled`, `zones_changed` | event | `activation_id`; none; `zone_set` | `observed` |
| `session_closed` | event | `details` of the portal session's `Closed` signal | `observed` |
| `signal_watch` | event | `signal`, and `watching` not read with the reason: A signal that could not be subscribed to | `observed` |
| `session_close` | snapshot | `closed`, not read with the reason. Written only when the session's `Close` went wrong | `observed` |
| `session_fault` | snapshot | Written only when the session was not opened, as the last record: The fault of the step that failed. `kind` (`not_available`, `refused`, `failed` or `timed_out`), `message`, and `bus_error` when a D-Bus peer answered the call with an error: `name` (for example `org.freedesktop.DBus.Error.Failed`) and `message`, the peer's own words, the second absent when the reply carried none. The records before it are the session as far as it got | `observed` |

### `ext-data-control` and `wlr-data-control`

The two data-control protocols, in a build with the `clipboard` feature. Function `clipboard`. They are
one client built for each protocol, and their events are the same in everything recorded here, so both
write the same members; a record's `mechanism_id` says which protocol it came through. `observe` and
`clipboard routes` run both and read no content. `clipboard observe` runs one, for a duration, and reads
content with `--read`.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `global_bound` | snapshot | `interface` (the manager), `version` | `observed` |
| `get_data_device` | op | `seat_global`: The instrument asking for a seat's device, which is what makes the compositor send that seat's selections | `requested` |
| `seat_name` | event | `seat_global`, `name` | `observed` |
| `data_offer` | event | `offer`: The compositor introduces an offer. The number is the object's, and is used again once the offer is gone. Resource `offer`. `initial` (true) when it arrived as the state the client found, see below | `observed` |
| `offer` | event | `offer`, `mime_type`: One mime type the offer can be read as. Correlation: The offer. `initial` as in `data_offer` | `observed` |
| `selection`, `primary_selection` | event | `seat_global`, `offer`, which is `"null"` when the selection is empty. `initial` as in `data_offer` | `observed` |
| `finished` | event | `seat_global`: The device is no longer valid | `observed` |
| `receive` | op | Only with `--read`. `read` (the read's number, from zero), `offer`, `selection` (`selection` or `primary_selection`), `mime_type` | `requested` |
| `received` | event | `read`, `offer`, `selection`, `mime_type`, and what came through the pipe: `bytes`, `sha256`, `complete` (whether the read ended with the end of the data), `ended` (`end_of_data`, `limit_reached`, `timed_out`, `window_ended` or `failed`, then with `error`), and `content_kept` only when `--keep-content` was given | `requested`, `first_byte` when a byte arrived, `ended` |
| `content_not_read` | snapshot | `offer`, `selection`, `reason`, `offered`: A selection that was to be read and offers none of the mime types wanted | `observed` |

A client that asks for a seat's device is sent the selections as they are at that moment. Those events are
the state the client found and no change it watched: They arrive before the two round trips that follow
the binding have been answered, and each `data_offer`, `offer`, `selection` and `primary_selection` among
them has `initial` true. An event that arrives later has no `initial` member. A capture of a build before
2026-11-27 has the member nowhere, and its first selection events may be such a state all the same.
`dsitell clipboard` times nothing from the set to a selection marked `initial`: When the watcher was told of
it is when the watcher connected.

A selection's content is never in a capture unless `--keep-content` put its first bytes there. `sha256` is
the SHA-256 of the bytes that were read, as 64 hexadecimal digits, and is the fingerprint of the whole
content only when `complete` is true. It is not a secret: Short content, a password or a word, can be found
from its fingerprint by trying candidates. The three stamps of `received` are all on the instrument's
clock, and `instrument_arrival_ns` is when the read ended.

### `portal-clipboard`

The portal's Clipboard interface, on a RemoteDesktop session, in a build with the `clipboard` and `eis`
features. Function `clipboard`. It shows a permission dialog. `observe --allow-dialogs` opens the session,
records whether the clipboard was enabled, and ends it; `clipboard observe --route portal` then watches.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `frontend_before` | snapshot, or op when a start was asked for | How the portal was found before the session's first call, as in `eis` | `observed`; with a start, `requested` and `answered` too |
| `portal_activate_portal` | op | Written only when the portal was not running. `phase`, `awaits_person` (false) | `phase_start` and `phase_end` |
| `portal_connect_portal`, `portal_connect_clipboard`, `portal_create_session`, `portal_request_clipboard`, `portal_select_devices`, `portal_start` | op | `phase`, `awaits_person`. `portal_request_clipboard` is `RequestClipboard`, which has to come before `Start`; `portal_start` is the step a person answers | `phase_start` and `phase_end` |
| `clipboard_version` | snapshot | `version` of the Clipboard interface, `remote_desktop_version` | `observed` |
| `clipboard_enabled` | snapshot | `enabled`: What the portal's answer to `Start` says about the clipboard | `observed` |
| `selection_owner_changed` | event | The signal as sent, and what was read of it. As sent: `body_signature` (the D-Bus signature of the signal's body, `oa{sv}`), `session_handle` (the session's object path) and `options`, every entry of the options dictionary as `key`, `signature` (the D-Bus signature of the entry's value) and `value`, in the order of the keys, since a dictionary has none. Read from the options: `mime_types`, a list of strings, and `session_is_owner` only when the portal sent it as a boolean. `mime_types` is read from a value of signature `as`, which is what the interface describes, and from one of signature `(as)`, a structure that holds the array, which is what GNOME Shell 48.7 sent on 2026-11-27 (nothing is claimed here about other versions or desktops). It is left out when the options have no such key, and is not read, with the reason, when its value has any other signature. A body that is not a session and options has `options` and `mime_types` not read, with the reason. A selection is cleared only when `options` is there and `mime_types` is an empty list or left out. A capture of a build before 2026-11-27 has `mime_types` and `session_is_owner` alone, and an empty list there may be a list that build did not read | `observed` |
| `selection_read` | op | Only with `--read`. `read`, `mime_type`, `answer` (`ok`, or not read with the portal's error) | `requested` and `answered` |
| `received` | event | As for the data-control protocols, without `offer`. `requested` is when `SelectionRead` was called. The pipe `SelectionRead` hands out is waited on until it can be read and read until the source closes its end, `--max-bytes` or `--read-timeout`; one that never became readable has `ended` `timed_out` and no `first_byte` | `requested`, `first_byte`, `ended` |
| `content_not_read` | snapshot | `selection`, `reason`, `offered` | `observed` |
| `session_closed` | event | `details` of the portal session's `Closed` signal | `observed` |
| `signal_watch` | snapshot | `signal`, and `watching` not read with the reason: A signal that could not be subscribed to | `observed` |
| `session_close` | snapshot | `closed`, not read with the reason. Written only when the session's `Close` went wrong | `observed` |
| `session_fault` | snapshot | Written only when the session was not opened, as the last record: The fault of the step that failed. `kind` (`not_available`, `refused`, `failed` or `timed_out`), `message`, and `bus_error` when a D-Bus peer answered the call with an error: `name` (for example `org.freedesktop.DBus.Error.Failed`) and `message`, the peer's own words, the second absent when the reply carried none. The records before it are the session as far as it got | `observed` |

The interface has no signal for the selection as it is when the session starts, so the records hold
changes and not the first state.

### `wayland-outputs`

`wl_output` and `xdg-output`, in a build with the `outputs` feature. Function `outputs`. Every record but
`global_bound` has the resource `output`, whose `id` is the registry's name for the output's global.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `global_bound` | snapshot | `interface` (`wl_output` or `zxdg_output_manager_v1`), `version`, and `global` for an output | `observed` |
| `wl_output.geometry` | event | `x`, `y`, `physical_width`, `physical_height` (millimeters), `subpixel` and `transform` (each `raw`, and `name` where the protocol names the number), `make`, `model` | `observed` |
| `wl_output.mode` | event | `flags` (a bitmask of `current`, `preferred`), `width`, `height`, `refresh` in millihertz | `observed` |
| `wl_output.scale` | event | `factor`: A whole number, which is all this event can carry | `observed` |
| `wl_output.name`, `wl_output.description` | event | `name`; `description` | `observed` |
| `wl_output.done` | event | none | `observed` |
| `xdg_output.logical_position`, `xdg_output.logical_size` | event | `x`, `y`; `width`, `height`, in the compositor's logical coordinates | `observed` |
| `xdg_output.name`, `xdg_output.description`, `xdg_output.done` | event | `name`; `description`; none | `observed` |

### `wlr-output-management`

The heads and modes of `zwlr_output_manager_v1`, in a build with the `outputs` feature. Function `outputs`.
A head and a mode are named by their object's number, which is what ties a `head.current_mode` to the
`mode.size` and `mode.refresh` of that mode.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `global_bound` | snapshot | `interface`, `version` | `observed` |
| `head` | event | `head`: The manager announces a head | `observed` |
| `head.name`, `head.description`, `head.make`, `head.model`, `head.serial_number` | event | `head`, and the string | `observed` |
| `head.physical_size` | event | `head`, `width`, `height` in millimeters | `observed` |
| `head.mode` | event | `head`, `mode`: The head announces one of its modes | `observed` |
| `head.enabled` | event | `head`, `enabled`: An integer in the protocol, zero for disabled | `observed` |
| `head.current_mode` | event | `head`, `mode` | `observed` |
| `head.position`, `head.transform`, `head.scale` | event | `head`, and `x`, `y`; `transform` (`raw`, `name`); `scale`, a fraction | `observed` |
| `head.adaptive_sync`, `head.finished` | event | `head`, and `state` | `observed` |
| `mode.size`, `mode.refresh`, `mode.preferred`, `mode.finished` | event | `mode`, `head`, and `width`, `height`; `refresh` in millihertz | `observed` |
| `done` | event | `serial`: The state up to here is whole, and a configuration is built against this serial. Correlation: The serial | `observed` |
| `finished` | event | none | `observed` |

### `kde-output-device`

Runs when the compositor advertises `kde_output_device_v2` or `kde_output_device_registry_v2`, in a build
with the `outputs` feature. Function `outputs`. This is how KWin describes each output: Through a
`kde_output_device_v2` object, which sends a client everything the compositor knows about that output. How
a client comes by the objects differs by release, and the dissector does whichever is offered:

- One `kde_output_device_v2` global for each output, which KWin on Plasma 6.5.6 advertises (version 16
  there). The dissector binds each.
- `kde_output_device_registry_v2`, which KWin 6.8.2 advertises in the place of those globals (version 26
  there). The dissector binds it and is sent an `output` event with a new device object for each output.

Each `global_bound` record names the interface that was bound, which is how a capture says which way its
devices came. Where `kde_output_order_v1` is advertised it is bound as well, and its events are the names of
the outputs in the order the desktop places its parts on them.

Nothing is asked for and nothing is changed, and the dissector declares no gate. Binding is all it sends:
The requests these interfaces have (`stop` of the registry, `release` of a device or a mode, `destroy` of
the order) only end a client's own objects, and none is sent. The interface that changes outputs,
`kde_output_management_v2`, is another global with another protocol file and is never bound by this
dissector. The driver `set-kde-output` binds it, and is described under the drivers below.

The device protocol's definition is `protocols/kde-output-device-v2.xml` in this repository, version 26 of
the three interfaces. It was fetched on 2026-11-27 from
<https://invent.kde.org/libraries/plasma-wayland-protocols/-/raw/c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e/src/protocols/kde-output-device-v2.xml>,
which is commit `c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e`, the tag v1.23.0 of KDE's
plasma-wayland-protocols, and its license is MIT-CMU (`protocols/README.md`). The types are generated from
it by `wayland-scanner`. The `wayland-protocols-plasma` crate holds version 11 of that file, without the
registry, and is used for `kde_output_order_v1` only. A compositor that advertises a later version than 26
is bound at 26 and then sends no event that was added after it; `global_bound` holds both versions and says
that the later events were not read. A capture of a build before this one bound device globals only, at
version 11, and holds no record of a registry.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `global_bound` | snapshot | `interface` (`kde_output_device_v2`, `kde_output_device_registry_v2` or `kde_output_order_v1`), `version` (the one bound), `advertised_version`, `global` (the registry's name for the global), and, when the compositor's version is later than this build describes, `later_events`, not read with the reason | `observed` |
| `global_not_bound` | snapshot | Written for a `kde_output_device_registry_v2` advertised below version 21, which the protocol makes an error to bind: `interface`, `advertised_version`, `global`, and `bound`, not read with the reason | `observed` |
| `registry.output` | event | `device`: The registry announced an output and made its device object, whose number this is. The record has an `output` resource in the phase `created` | `observed` |
| `registry.finished` | event | Nothing. The protocol sends it in answer to `stop`, which is never sent, so it is recorded only if a compositor sends it unasked | `observed` |
| `device.geometry` | event | `device`, `x`, `y` (the position in the compositor's space), `physical_width`, `physical_height` in millimeters, `subpixel` and `transform` (each `raw`, and `name` when the protocol has one for it), `make`, `model` | `observed` |
| `device.mode` | event | `device`, `mode`: The device announces one of its modes. The number is the mode object's, and is used again once the mode was removed | `observed` |
| `device.current_mode` | event | `device`, `mode` | `observed` |
| `device.scale` | event | `device`, `factor`, a fraction | `observed` |
| `device.enabled` | event | `device`, `enabled`: An integer in the protocol, zero for disabled | `observed` |
| `device.name`, `device.uuid`, `device.serial_number`, `device.eisa_id`, `device.icc_profile_path`, `device.hdr_icc_profile_path`, `device.replication_source` | event | `device`, and the string, under `name`, `uuid`, `serial_number`, `eisa_id`, `profile_path`, `profile_path` and `source` (the identifier of the output this one mirrors) | `observed` |
| `device.edid` | event | `device`, `raw`: The monitor's EDID block in Base64, as sent | `observed` |
| `device.capabilities` | event | `device`, `flags`: A bit field (`raw`, and `names` for the bits `overscan`, `vrr`, `rgb_range`, `high_dynamic_range`, `wide_color_gamut`, `auto_rotate`, `icc_profile`, `brightness`, `built_in_color`, `ddc_ci`, `max_bits_per_color`, `edr`, `sharpness`, `custom_modes`, `auto_brightness`, `hdr_icc_profile`, `abm_level`, `disable`) | `observed` |
| `device.vrr_policy`, `device.rgb_range`, `device.auto_rotate_policy`, `device.color_profile_source`, `device.hdr_color_profile_source`, `device.color_power_tradeoff`, `device.edr_policy` | event | `device`, and the value as `raw` with the protocol's `name`, under `vrr_policy`, `rgb_range`, `policy`, `source`, `source`, `preference` and `policy` | `observed` |
| `device.overscan`, `device.high_dynamic_range`, `device.wide_color_gamut`, `device.sdr_brightness`, `device.sdr_gamut_wideness`, `device.brightness`, `device.dimming`, `device.ddc_ci_allowed`, `device.max_bits_per_color`, `device.automatic_max_bits_per_color_limit`, `device.sharpness`, `device.priority`, `device.auto_brightness`, `device.abm_level` | event | `device`, and the number as sent, under `overscan`, `hdr_enabled`, `wcg_enabled`, `sdr_brightness`, `gamut_wideness`, `brightness`, `multiplier`, `allowed`, `max_bpc`, `max_bpc_limit`, `sharpness`, `priority`, `enabled` and `level` | `observed` |
| `device.max_bits_per_color_range` | event | `device`, `min_value`, `max_value` | `observed` |
| `device.brightness_metadata` | event | `device`, `max_peak_brightness`, `max_frame_average_brightness` in nits, `min_brightness` in 0.0001 nits | `observed` |
| `device.brightness_overrides` | event | `device`, `max_peak_brightness`, `max_average_brightness`, `min_brightness`, each minus one where there is no override | `observed` |
| `device.done` | event | `device`: Everything about the output has been sent | `observed` |
| `device.removed` | event | `device`: The output is gone and the object sends nothing more | `observed` |
| `mode.size`, `mode.refresh`, `mode.preferred`, `mode.removed` | event | `mode`, `device` (the device that announced the mode, or null), and `width`, `height`; `refresh` in millihertz | `observed` |
| `mode.flags` | event | `mode`, `device`, `flags`: `raw`, and `name` when the value is one entry of the protocol's enumeration (`custom`, `reduced_blanking`) | `observed` |
| `mode.cvt` | event | `mode`, `device`, and the mode's timings as sent: `dot_clock` in kilohertz, `hdisplay`, `hsync_start`, `hsync_end`, `htotal`, `hskew`, `vdisplay`, `vsync_start`, `vsync_end`, `vtotal`, `vscan`, `flags` | `observed` |
| `order.output` | event | `output_name`: One output of `kde_output_order_v1`'s list, by its `wl_output` name. The records are in the order sent | `observed` |
| `order.done` | event | Nothing: The list is complete, and the next `order.output` begins a new one | `observed` |

`device` is the registry's name of the output's global where each output is a global, and the number of the
device object where the registry handed it out. Every `device.` record, and every `mode.` record whose
device is known, has an `output` resource whose `id` is that number. A mode's size and rate arrive after the
device named the mode, so a reader takes a device's current mode by the mode's number once all records are
in.

### `mutter-display-config` and `kscreen`

The display configuration interface of GNOME and of KDE, on the session bus, in every build. Function
`outputs`. Each makes one call that reads, and only when the interface's bus name has an owner.

Such a service is started on demand, by its first caller. On the two KWin sessions looked at, the name had
no owner: `org.kde.KScreen` was unowned on Plasma 6.5.6, and on Plasma 6.8.2 it was unowned and D-Bus did
not list it as activatable, so there the service is not there at all, and KWin describes its outputs through
`kde_output_device_v2` (above). `dsitell health` says that of the KScreen route on a KWin session, and
raises nothing on it. A name with no owner is recorded
with whether the bus can start it, the dissector's outcome is `not_available` with that in its detail, and
neither says which desktop the session is. With `--wake-services` the dissector asks the bus to start a
service that is not running, unless the bus does not list it, and the start is a record of its own between
the `service` record as found and the one afterwards.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `service` | snapshot | `bus_name`, `has_owner`, `owner` (the connection, or null), `activatable` (present only when there is no owner: Whether D-Bus lists the name among those it can start a program for, or not read with the reason), `interface`, `method`: Who was asked, and what. A capture from a build before `has_owner` has this record only when the name had an owner | `observed` |
| `service_activation` | op | Written only with `--wake-services` when the name had no owner: `bus_name`, `method` (`org.freedesktop.DBus.StartServiceByName`), `requested_by` (which names the flag), and `result` (`started` or `already_running`, or not read with the reason the request failed). It stands between two `service` records | `requested` and `answered` |
| `reply` | snapshot | `interface`, `method`, `signature` (the D-Bus signature of the reply's body, which says of what types the answer was sent) and `read` (whether this build turned the body into values). When `read` is false, also `body_bytes` and `values`, not read with the reason, and there is no answer record | `observed` |
| `current_state` | snapshot | `mutter-display-config`: The answer of `GetCurrentState`, its four values under the names the interface gives them, `serial`, `monitors`, `logical_monitors` and `properties`, each as sent. A value a later version adds is under `argument_<n>` | `requested` and `answered` |
| `config` | snapshot | `kscreen`: The answer of `getConfig`, which is one map, recorded as that map with its keys sorted | `requested` and `answered` |

Nothing inside an answer is renamed or reshaped: A structure is a list of its fields in order, and a
dictionary a map. Mutter's `monitors` is a list of `((connector, vendor, product, serial), modes,
properties)`, and a mode is `(id, width, height, refresh, preferred_scale, supported_scales, properties)`
with `is-current` among the properties of the mode in use. KScreen's `outputs` holds one map for each
output, with `name`, `enabled`, `scale`, `currentModeId` and `modes`. `dsitell` reads both by those places
and keys, and an answer of another shape describes no output to it.

The reading of KScreen's answer has not been held against an answer from a live session yet: The one live
KDE run found the service not started. It is therefore tolerant. `outputs` and `modes` are each read as a
list or as a map by identifier, the mode in use is matched whether its identifier is text or a number, and
a value that is missing or of another kind leaves that one fact unread. The `config` record holds the
answer as sent and the `reply` record its signature, which is what a capture taken with `--wake-services`
on KDE gives to check the reading against.

## What each driver records

A clipboard or output command of `dsido` lists one driver among its `dissectors`, whose `mechanism_id`
starts with `set-` and whose gates say that it has side effects. `output set` has three, one for each
interface a desktop changes an output through, and a capture lists the one the command took. As with an injector, the capture is
written also when the driver fell short or the command was ended, with the records made until then.

`set-ext-data-control` and `set-wlr-data-control` (function `clipboard`) write the watcher's members for
what they see of the selections, and these:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | `action` (`set_selection`), `selection`, `seat_global`, `mime_types`, `bytes` and `sha256` of the content (and `content_kept` only with `--keep-content`), `hold_ms`, and `replaces_mime_types`: What the selection offered before, which is replaced and not put back | `requested` |
| `set_selection`, `set_primary_selection` | op | `seat_global` | `requested` and `sent` |
| `send` | event | The compositor asks the source for the content, for a reader: `mime_type`, `fd` as a marker, and `bytes_written`, or not read with the error | `observed` and `written` |
| `cancelled` | event | Another client took the selection | `observed` |
| `selection_released` | op | `how` (`hold_elapsed`, `cancelled` or `cut_short`), `sends` | `requested` |

`set-portal-clipboard` (function `clipboard`) writes the session records of `portal-clipboard`, `action`
and `selection_released` as above, and:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `set_selection` | op | `answer` (`ok`, or not read with the portal's error) | `requested` and `answered` |
| `selection_transfer` | event | The portal asks for the content. `body_signature` (the D-Bus signature of the signal's body, `osu`), `session_handle`, `mime_type`, `serial`. A body of another signature has `mime_type` and `serial` not read, with the reason, and is not answered, since it names no serial | `observed` |
| `selection_write` | op | `serial`, `answer`: The call that hands out the pipe | `requested` and `answered` |
| `selection_write_done` | op | `serial`, `bytes_written` (or not read with the error), `success`, `answer`. The pipe `SelectionWrite` hands out is waited on and written until the reader has taken all of the content, and closed before this call | `written`, `requested` and `answered` |

`set-wlr-output` (function `outputs`) writes every member of `wlr-output-management` under its own
mechanism, since it reads the heads through the same protocol and the events a change causes arrive on
its connection, and these:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | `action` (`set_output`), `output`, `head`, `set` (what was asked for: `mode`, `scale`, `transform`), `test_only`, `hold_ms` | `requested` |
| `state_before`, `state_after` | snapshot | The head's state: `head`, `name`, `enabled`, `mode` (`mode`, `width`, `height`, `refresh`), `scale`, `transform`, `position`. `state_after` also has `restored`, whether it is the state that was read first | `observed` |
| `test`, `apply` | op | `configuration` (its number, from zero), `purpose` (`test`, `apply` or `restore`; a restore is an `apply`), `serial`, `head`, `set`. Correlation: The configuration's number | `requested` and `sent` |
| `configuration.succeeded`, `configuration.failed`, `configuration.cancelled` | event | `configuration`: The compositor's answer | `observed` |
| `round_trip_unanswered` | event | Written only when the compositor answered a configuration and then did not answer the round trip that follows, in which the events of the changed state arrive: `configuration`, `purpose`, `ended_by` (`out_of_time`, or `command_ended` when the command was ended meanwhile) and `wait_ms` (the wait the answer and the round trip share). The answer stands. The head's state as read afterwards may then be the state before the change | `observed` |

The other two output drivers write `action`, `state_before`, `state_after`, `test` and `apply` with the
same fields and stamps, so that one reading serves all three, and keep their interface's own words for
everything else. In `state_before` and `state_after` the first field is `monitor` or `device` in the place
of `head`.

`set-mutter-display-config` (function `outputs`) is the driver on GNOME, through
`org.gnome.Mutter.DisplayConfig` on the session bus. `docs/reference/display-configuration.md` says where
its two method signatures were read. It writes:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `service` | snapshot | As in `mutter-display-config`: `bus_name`, `has_owner`, `owner`, `interface`, `method`. A name with no owner ends the driver as not available; nothing is started | `observed` |
| `interface_described` | snapshot | What the running service declares, from its own introspection document: `interface`, `get_current_state_out` and `apply_monitors_config_in`, each with `declared` (the signature, or not read when the method is not declared) and `expected`; `monitors_changed_signal`; `as_expected`; and `expected_from`, the file, commit and date the expected signatures were read from. With `as_expected` false nothing is applied and the driver ends as refused | `observed` |
| `apply_allowed` | snapshot | `property` (`ApplyMonitorsConfigAllowed`) and `value`, or not read with the reason. False ends the driver as refused | `observed` |
| `monitors_changed_watch` | snapshot | Written only when the signal could not be subscribed to: `watching`, not read with the reason | `observed` |
| `reply`, `current_state` | snapshot | Each `GetCurrentState`, as `mutter-display-config` records it: The reply's signature, and the answer raw with its `serial`. One before the change, one before the restore, for the serial, and one after it | `requested` and `answered` on `current_state` |
| `action` | op | As above, with `monitor` (the monitor's place in Mutter's list) for `head`, `output` (the connector), and `apply_method`: The method the change is applied and restored with, `temporary` (1) unless `--persistent` asked for `persistent` (2) | `requested` |
| `test`, `apply` | op | `configuration`, `purpose`, `serial`, `method` (`verify`, `temporary` or `persistent`, with its number) and `logical_monitors`: The whole arrangement that was sent, each logical monitor with `x`, `y`, `scale`, `transform`, `primary` and its `monitors` (`connector`, `mode`). The `test` is the call with the method `verify` | `requested` |
| `configuration.returned`, `configuration.error` | event | Mutter's answer to the call: A plain return, or a D-Bus error, with `error` (`name`, and `message` when it carried one) | `observed`, and `requested`, when the call was made |
| `monitors_changed` | event | The signal `MonitorsChanged`: `signal`, `body_signature` (empty; the signal carries nothing) | `observed` |

`set-kde-output` (function `outputs`) is the driver on KWin, through `kde_output_management_v2`. It writes
every member of `kde-output-device` under its own mechanism, since a configuration names an output and a
mode by their objects and the events a change causes arrive on its connection, a `global_bound` for the
management global with the version it was bound at, and these:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | As above, with `device` for `head`, and `tested`: Not read, with the reason that the protocol has no request that tests a configuration | `requested` |
| `apply` | op | `configuration`, `purpose` (`apply` or `restore`), `device`, `set`. There is no `test` | `requested` and `sent` |
| `configuration.applied`, `configuration.failed` | event | `configuration`: KWin's answer | `observed` |
| `configuration.failure_reason` | event | `configuration`, `reason`: Sent before a `failed`, from version 12 of the protocol. It is not an answer | `observed` |
| `round_trip_unanswered` | event | As for `set-wlr-output` | `observed` |

The restore names the mode by its size and rate among the device's modes as they then are, since KWin may
announce a device's modes anew under other numbers when one is set.

`play-audio-marker` (function `audio`) is the driver of `dsido audio play`. Its name does not start with
`set-`; it is a driver all the same, and its gates say that it has side effects. It writes
`stream_connect` (with `direction` `output`), `node_param`, `state_changed`, `param_changed`, `link`,
`stream_closed` and `core_error` as `audio-monitor-stream` does, and these:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | `action` (`play_marker`), `marker` (`mls-11x2`), `marker_frames`, `rate`, `channels`, `sample_format`, `level_dbfs`, `amplitude`, `repeat`, `interval_frames`, `lead_frames`, `tail_frames`, and `node` when `--node` named one | `requested` |
| `buffer_written` | op | One buffer the graph asked for and was handed back: `datas`, `requested_frames` (what the graph said it wanted; zero is no hint), `frames` (what was written), `first_frame`, `stream_time` as above, and `marker` when the buffer holds part of one: `index`, `first_frame` (the marker's), `marker_frame` (where in the marker this part begins; zero for the part that begins it), `offset_in_buffer` and `frames`. `batch_ref` is the buffer's number | `requested` (when the buffer was dequeued) and `written` (when it had been filled and was handed back), on `instrument_arrival`; `stream_time_now` on `kernel_monotonic` |
| `marker_played` | op | Follows the buffer that begins a marker: `index`, `first_frame`, `buffer`, `offset_in_buffer` (always zero: A marker begins with a buffer) and that buffer's `stream_time`, whose `delay` is what the stream reported for itself at that moment | As that buffer's |

`animate-screen` (function `capture`) is the driver of `dsido screen animate`. Its name does not start
with `set-` either. It is the window of `input-witness` presenting on a schedule of its own, and writes
that window's `window_requested` (whose `markers` has the `emitter` `animation`), `configured`,
`surface_enter`, `surface_leave`, `presentation_clock`, `frame_callback`, `presented`, `discarded`,
`window_closed`, `marker_not_drawn` and `round_trip_unanswered` under its own mechanism, and these:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | `action` (`animate`), `rate_hz`, `period_ns`, `pattern` (`marker` or `flash`), `duration_ms` | `observed` |
| `commit` | op | One frame: `commit` (its number, from zero), `tick` (the tick of the schedule it is for) and `marker`, the counter its screen marker carries, which is the commit's number modulo 65536, or `"null"` in a window too small for one | `deadline`, when the tick was due, and `requested`, when the commit was made, both on the instrument's clock |
| `deadline_missed` | event | Ticks that got no frame: `first_tick`, `ticks`, `reason` (`woke_late`, the instrument reached the tick more than a period late; `no_free_buffer`, the compositor still held every buffer; `not_configured`; `buffers_not_made` or `buffer_not_written`, with a `buffer` record that holds the error) and `late_by_ns` | `deadline` and `observed` |
| `animation_ended` | event | `how`, as `witness_ended` has it, and `commits` | `observed` |

Tick `n` is due `n` periods after the first. The window binds no seat and receives no input. A `presented`
record is the compositor saying a frame was shown, and a `discarded` record that a later commit replaced it
first: Which frames were on the screen is read from those, and never from the commits alone.

`stream_closed` of this driver also has the `how` values `run_not_finished`, when the graph did not ask
for the buffers of the whole run in its length and five seconds more, and `buffer_not_writable`. The
capture holds no sample: What was played is the marker named in `action`, at the level given there.

`load-cpu` and `load-memory` (function `machine`) are the drivers of `dsido load cpu` and `dsido load
memory`. Their captures begin and end with a `machine_state` record of `machine-state`, described above.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | `action` (`load`), `kind` (`cpu` or `memory`), `duration_ms`, and `workers` or `megabytes` | `observed` |
| `load_started` | op | `load-cpu`: `workers`. `load-memory`: `megabytes`, `bytes_touched` and `pages_touched` | `load_started`; for memory also `touched`, when the last page had been written |
| `load_announced` | op | `announced`: True when the note of the load was written under `$XDG_RUNTIME_DIR/lamco-dsi-tools`, and not read with the reason when it was not | `observed` |
| `worker_ended` | op | `load-cpu` only: `worker`, and `steps`, how far the thread counted | `worker_started` and `worker_ended` |
| `load_ended` | op | `how` (`duration_elapsed`, or `cut_short_by_time_limit`, `cut_short_by_interrupt` or `cut_short_by_termination`), `instrument_cpu_ns`, the processor time the instrument's own process used from the load's start to its end (`CLOCK_PROCESS_CPUTIME_ID`), `instrument_cpu_total_ns`, the same clock's reading at the end, and `steps` of all workers (`load-cpu`) or `pages_read_back` (`load-memory`) | `load_started` and `load_ended` |

`steps` is a count of turns of a plain loop. It says what the threads got done and compares two runs of one
build on one machine. It is no unit of work, and nothing is computed from it.

`inhibit-idle` (function `session`) is the driver of `dsido session inhibit`. The same records, without the
`action` and `inhibit_ended`, are written under `animate-screen` by `dsido screen animate --inhibit-idle`,
in front of and behind the window's own.

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | `action` (`inhibit`), `what` (`idle`), `duration_ms`, and `who` and `why`, the two strings both services are given | `observed` |
| `inhibitor` | op | One interface that was asked: `interface` (`logind` or `screen_saver`), `call`, the call with its arguments, `held`, whether a lock was given, `answered`, what the service answered in words, and `fault_kind` when it gave none. For `logind`: `what` (`idle`), `mode` (`block`), and three properties of logind's manager, `idle_action` and `idle_action_usec` (what logind itself does when the system is idle, which is all its inhibitor is documented to hold off) and `block_inhibited_after`, read after the call. For `screen_saver`: `objects_described`, a list of each object path that was introspected with `declares_inhibit`, whether its own description has `Inhibit` taking two strings and answering with one unsigned number; `object_path`, the one that was called; and `cookie` | `requested` and `answered` |
| `inhibitor_names` | snapshot | `bus` (`session`) and `names`: For each of seven names that were looked up and not called, `name`, `owner` (the unique name, `"null"` for none), `owner_program`, the name of the owner's process, and `activatable`, whether the bus could start a service for it | `observed` |
| `inhibitor_announced` | op | `note`, the path of the note under `$XDG_RUNTIME_DIR/lamco-dsi-tools`, or not read with the reason | `observed` |
| `inhibitor_released` | op | `interface`, `how` (logind's lock ends when its descriptor is closed; the session's with `UnInhibit` and the cookie), `released`, and `answered` when the call failed. For `logind` also `block_inhibited_after` | `requested` and `answered` |
| `inhibit_ended` | op | `how`, as `load_ended` has it | `held_from` and `held_until` |

The names looked up are `org.freedesktop.ScreenSaver`, `org.freedesktop.PowerManagement.Inhibit`,
`org.gnome.SessionManager`, `org.gnome.ScreenSaver`, `org.kde.Solid.PowerManagement.PolicyAgent`,
`org.kde.screensaver` and `org.xfce.ScreenSaver`. Only the first is ever called, and only where something
owns it. Which program owns a name is read from the bus when the command runs and is never assumed.

## What each injector records

A capture `dsido` wrote has `tool` `dsido` and lists one injector among its `dissectors`, with the gates
that keep it out of `dsisee`: `side_effects` true, `permission_dialog` true for `inject-eis`, and
`needs_privilege` true for `inject-kernel`. The capture is written also when the injector fell short, or
when the time limit or a signal ended the command: It then holds the outcome and every record the injector
had made until then, so the action, the helper's start or the portal's steps, and each step already sent
are there, under an outcome that says how it ended.

Every injector writes these, under the same names:

| `member` | Kind | Payload fields | Stamps |
|---|---|---|---|
| `action` | op | What was asked for: `action` (`key`, `text`, `click`, `move`, `scroll` or `touch`), its parameters (`key` and `shift`; `text`, `typed`, `skipped` and `key_table`; `button`, `x`, `y`; `dx`, `dy`; for a touch `gesture` (`tap` or `drag`), `touch_id`, `x`, `y` where the finger goes down, and for a drag `to_x`, `to_y`, `motions` and `step_ms`, the time after each motion, which a capture from before 2026-11-28 does not hold and was then 10), `extent` (`width`, `height`) and `steps_planned`. When the action was read from an earlier capture and sent again by a `replay` command, also `replay_of`: `route` (the injector that recorded it), `tool_version` and `closed` (when that capture was closed, or `"null"`). The earlier file's name is not recorded | `requested` |
| `touch_wait` | snapshot | With `--wait-witness`, for a touch through libei or the kernel route: The wait for a witness's note to say its seat has the touch capability and the witness holds a `wl_touch`, after the touchscreen device is there and before the first touch step is requested. `touch` (whether one said so when the wait ended; the steps are sent either way), `limit_ms`, the limit of `--wait-witness`, and `witnesses`, as on `witness_wait`. No step's figure holds it | `wait_started`, `observed` |
| `settle` | snapshot | The time a device is given before the first step: On the libei route for a touch without `--wait-witness`, after the touchscreen device starts emulating; on the kernel route after the device is created, for every action, as the helper reported it. `settle_ms`, what was asked for. No step's figure holds it | `settle_started`, `settle_ended` |
| `witness_wait` | snapshot | With `--wait-witness`: The wait for a witness window to say it has the keyboard focus, before anything of the route is opened. `focused` (whether one had it when the wait ended; nothing is sent when none did, and the injector is then listed as `not_available`), `limit_ms`, and `witnesses`, how many witness windows left a note, or not read with why the notes could not be looked for. It comes before the `action` record, so no step's figure holds it | `wait_started`, `observed` |
| `action` (a text) | op | Beside `text`, `typed` and `skipped`: `key_table`, the table the keys were read from (`US layout, kernel key codes`, or the named layout's with the symbols it was generated from); `layout`, present when `--layout` named one; and `refused`, present when a character was refused, a list of each such character once with `character`, `code_point` (as `U+005E`) and `reason`: The layout has no key for it, or has it only on a dead key | `requested` |
| `keymap` (libei) | snapshot | Beside `whose`, `announced`, `format` and `size`: `sha256` of the keymap's bytes, `symbols`, the name its text gives its symbols (`xkb_symbols "pc+de+inet(evdev)"`) or not read when it names none, and `layout`, which says the layout by that name or why none can be told. Not read with the reason when the keymap was larger than 1 MiB or its file could not be read. The keymap's text is not kept | `observed` |
| `keymap` | snapshot | Whose keymap decides what the keys produce: `whose`, and `layout`, which is the layout's name or not read with the reason. Written when the action presses a key | `observed` |
| `key` | op | `seq`, `key` (`raw`, the kernel key code, and `name` where the shared table has one), `state` (`pressed` or `released`) | see below |
| `button` | op | `seq`, `button` (`raw`, `name`), `state` | see below |
| `motion_absolute` | op | `seq`, `x`, `y`, `x_extent`, `y_extent` | see below |
| `motion` | op | `seq`, `dx`, `dy` | see below |
| `scroll` | op | `seq`, `axis` (`vertical` or `horizontal`), `notches` (positive is down, or right) | see below |
| `touch_down`, `touch_motion` | op | `seq`, `touch_id` (the touch point's number, which the injector gives it: Always 0, since an action is one finger), `x`, `y`, `x_extent`, `y_extent` | see below |
| `touch_up` | op | `seq`, `touch_id` | see below |
| `modifiers` | op | `inject-wlr` only: `seq`, `depressed`, `latched`, `locked`, `group` | `requested` and `sent` |

Each step has `requested`, the instrument's clock before the request was written, and `sent`, the
instrument's clock after the write or the flush returned, and between them the time the protocol itself
carries for the step, as a `client_monotonic` stamp, where it carries one. `seq` numbers the steps of one
command from zero and is the record's `correlation` (`positional`).

| Injector | Its own records | The protocol's time on a step |
|---|---|---|
| `inject-eis` | `frontend_before` and the `portal_` steps of `eis`, and its `session_fault` when the session was not opened; `seat_bound`, whose `bound_capabilities` holds `touchscreen` only for an action that touches; `device_ready_sent` as in `eis`, for each device at version 3 or later of `ei_device` that was announced while the command waited for its devices, with no resource; for such an action also `devices_granted`, a snapshot with `selected` and `granted`, the device types the session selected and those `Start` answered with, each a bitmask of `keyboard`, `pointer` and `touchscreen`; `device_used` for each libei device a step went through (`used_for`, `name`, `device_type`, and for an absolute pointer and a touchscreen its `regions`, each with `x`, `y`, `width`, `height` in logical pixels and `scale`, and `regions_bounds`, the smallest area that holds every region with a size, or `null` for a device that announced none); on `keymap`, `announced`, `format` and `size` of the keymap the device announced. On `scroll`, `discrete_x` and `discrete_y`. On `touch_down` and `touch_motion`, beside the `x` and `y` of the extent every route records: `sent_x` and `sent_y`, the position that was sent, which is the extent's laid over `regions_bounds`; `in_region`, whether that is inside a region of the device, and `region`, which by its place in `regions` or `null`; and `placed`, how in a sentence (scaled onto the bounding box, sent as given because the extent is that box, or sent as given because the device announced no region, with `in_region` false). The protocol's text has a touch that goes down outside the regions discarded with its later motions. A capture from before 2026-11-28 holds none of the five, and its positions were sent as given. An absolute pointer's position is sent as given | `frame_timestamp`: The timestamp of the libei frame the step was sent in |
| `inject-wlr` | `global_bound` for each manager (`interface`, `version`); on `keymap`, `format`, `size` and `text`, the whole keymap that was uploaded. On `scroll`, `axis_value` and `axis_source` | `time`: The time argument of the request, with `time_ms` in the payload. A `modifiers` request carries none |
| `inject-kernel` | `helper_started` (`helper`, `started_with`, `settle_ms`, and `settle_after_ms`, how long the device is kept after the last step); `privilege` (who the helper ran as, and the uinput node's presence, mode, owner and group); `device_created` (`name`, `syspath`, `devnode`, `capabilities`, which for a touch is the one line of a multitouch device: Slots of the kernel's protocol B, `ABS_MT_SLOT`, `ABS_MT_TRACKING_ID`, `ABS_MT_POSITION_X` and `ABS_MT_POSITION_Y`, with `BTN_TOUCH` and `INPUT_PROP_DIRECT`; `axes`, a list of every absolute axis the device was made with, each with `name` (the kernel's, as `ABS_MT_POSITION_X`), `minimum`, `maximum` and `resolution_per_mm`, where 0 says the axis has none: The two position axes of a touch device go from 0 to the extent less one with a resolution of 4, and the list is empty for a device with no absolute axis and absent in a capture from before 2026-11-28; stamps `requested` and `created`); `device_destroyed` (`frames_written`, how many frames of events the device was written, and `kept_after_last_event_ns`, from the last of them to the device being let go, `null` when nothing was written; stamps `first_event` and `last_event`, when the first and the last frame had been written, absent when none was, `destroy_requested`, when the helper let the device go, and `destroyed`, when that had returned. A capture from before 2026-11-28 has no field and the one stamp `observed`); for a touch `touch_mapping`, a snapshot after `device_created` (`advertised_x` and `advertised_y`, the two position axes as the helper reported them, each with `axis`, `minimum`, `maximum` and `resolution_per_mm`, or not read for a helper that reported none; `positions`, each end of the touch with `which` (`down_and_up` for a tap, `down` and `up` for a drag), `x` and `y` of the extent, `axis_x` and `axis_y`, the values written to the axes, which are the same numbers, and `x_share` and `y_share`, the position over the extent; `how`, the same in a sentence; and `output`, not read with the reason: Which output a desktop maps a touchscreen to is the desktop's to decide, and a uinput device names none). On a step, `written_by`. A touch point's number is its slot, and the tracking id the helper gave a contact is not reported back | None: The kernel stamps the event itself, and that time does not come back to the writer. `requested` and `sent` are the helper's readings of the clock `dsido` reads |

A touch goes through `inject-eis` and `inject-kernel`. `inject-wlr` has no protocol for one: Asked for a
touch, it writes the `action` record, opens nothing, and is listed as `not_available` with that reason.
So is `inject-eis` when the session was not granted the touchscreen or no libei device announced
`ei_touchscreen`; the detail says which. Each is the finding `INPUT-012`.

## Private details

A capture holds what the machine said, so it holds login names, user, group and session identifiers, the
host name, the machine identifier, home directory paths, bus names, addresses and process identifiers.
`dsitell bundle` writes a copy with the kinds in the table below replaced by placeholders, and keeps
process identifiers among other things. Read either before sharing it.

A capture holds no clipboard content: What a watcher or a driver records of a selection is its length and
its SHA-256. A fingerprint is not a secret, since short content can be found from it by trying candidates,
and `dsitell bundle` leaves fingerprints as they are. A capture taken with `--keep-content` holds the first
bytes of each content read or set, under `content_kept`, and the bundle does not remove them: Where they
are text it replaces in them what it replaces in any text, and what else they say stays.

### Placeholders in a redacted copy

A copy written by `dsitell bundle` or `dsitell scrub` holds a placeholder wherever one of these kinds of
value stood. A placeholder is the kind and a tag in angle brackets, as in `<user-3fa9c2d1>`:

| Kind | Placeholder |
|---|---|
| Login name | `<user-ID>` |
| User identifier | `<uid-ID>` |
| Group identifier | `<gid-ID>` |
| Host name | `<host-ID>` |
| Machine identifier | `<machine-id-ID>` |
| Home directory path | `<home-ID>` |
| Login session identifier | `<session-ID>` |
| Bus unique name | `<bus-ID>` |
| The identifier `KWin` gives an output (`uuid` of `kde-output-device`) | `<output-id-ID>` |
| MAC address | `<mac-ID>` |
| IPv4 address | `<ipv4-ID>` |
| IPv6 address | `<ipv6-ID>` |
| Mail address | `<mail-ID>` |
| Window title | `<title-ID>` |
| Stream title (`media.name`, `media.title`, `window.title`) | `<media-title-ID>` |
| Application identifier of a window, with `--redact-app-ids` | `<app-id-ID>` |

A placeholder can stand anywhere a text can: In a record's `member`, in the `kind` of its `resource`, as
a key of a map, in a text value, and in a byte value that is text, which is then as long as the redacted
text. A byte value that is not text (valid UTF-8 with no control character but a tab and the ends of
lines) is kept byte for byte. The name of a field the redaction goes by (`user`, `uid`, `title`) is
never replaced. A list in such a field (`groups`) holds a placeholder for each member. `SECURITY.md`
states by which rule each kind is found.

`ID` is eight hexadecimal digits, the start of a SHA-256 that is keyed, and more digits, two at a time, in
the rare case that two values of one copy would otherwise share a tag. The tag belongs to the value and
not to the order values were met in, which is what the placeholders rest on:

- Equal values have equal placeholders, and different values different ones, within a copy and across the
  copies of one set.
- A machine identifier has one placeholder everywhere: In a bundle of any of the machine's captures, and
  in any set. It is keyed with nothing but itself, which is 128 random bits, so its tag gives nothing
  away. Two captures therefore still name one machine after each was bundled by itself, and two machines
  never read alike. Until 2026-11-27 placeholders were numbered afresh in each file (`<machine-id-1>`),
  which made every bundled machine the same one to a tool that read two bundles.
- The other kinds are keyed with a digest of the machine identifiers the capture, or the set, names.
  One file bundled by itself and the same file scrubbed as a set of one are the same bytes, and two files
  of one machine bundled apart agree on every placeholder. In a set that names several machines one real
  value is still one placeholder in every file, and that placeholder is the set's own.
- The key is not in the copy and cannot be had from it, since the machine identifier is among what was
  replaced. A reader who guesses a login name or a user identifier has nothing to check the guess
  against. An unkeyed digest of `1000` would be the same in every copy anybody published. A reader who
  already has the machine identifiers a copy was keyed with can test a guess against every tag.
- A capture that names no machine is keyed with a digest of its own unredacted content. Its placeholders
  tie it to no other file, as nothing in it says which machine it came from.

In a file name `scrub` writes, a placeholder stands without its angle brackets (`host-3fa9c2d1.json`). A
field that held a numeric identifier holds the placeholder as a string. The boot identifier is kept as
recorded, so `dsitell` still tells one boot of a machine from another. A stream that `scrub` read is
written as one document, under its name with the extension `.json`, and keeps its `stream` member.
