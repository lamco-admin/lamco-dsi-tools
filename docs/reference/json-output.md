# JSON output reference

Every command of the three tools takes `--json` and then prints one JSON document on standard output in
place of text. Every document has `schema_version` as its first member, currently `v1`. A member that is
added later does not change the version, so a reader has to pass over members it does not know.

When a command fails, the document is an error object. `exit-codes.md` lists its kinds.

## dsisee

Every `dsisee` command prints a capture: The header, the environment, each dissector's outcome and the
records. `capture-format.md` describes every member.

Most commands add a `summary` member beside the records, holding what the command worked out from them:

| Command | `summary` |
|---|---|
| `portal diagnose`, `portal probe` | Counts: Whether the frontend has an owner at the end of the read, `frontend_activation` when the instrument started the portal with `--wake-portal` or `--wake-services` (the bus's `result` or the `failure`, and `took_ns`), interfaces exported, backends by source, the RemoteDesktop version with the version `ConnectToEIS` was added in, owner changes seen. |
| `pipewire diagnose` | The daemon's version, the object count, `values_skipped_as_malformed` when the dump was not valid JSON and was read with keyless values left out, and each node's name, class, state and port counts. |
| `pipewire probe` | The driver cycle timing: Signal interval as a distribution, gaps, the estimated cycle rate, the busiest follower. |
| `wayland diagnose` | The compositor a version method was used for, and how many version commands answered. |
| `wayland protocols` | The classification of the globals by the built-in table, marked as an interpretation. |
| `eis diagnose` | The level the built-in table assumes, with its label and basis. |
| `eis probe` | The life of the libei connection: `remote_desktop_version`, `phases` (each step with `name`, `awaits_person` and `elapsed_ns`), `dialog_wait_ns`, `handshake_ns`, `reached` (how far it got: `closed`, `no_seat` for a connection that stayed open with no seat announced, `seat_and_no_resume` for one that had a seat and saw no device resumed, or `device_resumed`), `seats`, `seat_after_handshake_ns`, `first_device_after_handshake_ns` and `first_resume_after_handshake_ns` (from the end of the handshake to the first seat, the first device and the first resume; each `null` when it never came), `devices` (each with `name`, `device_type`, `ei_device_version`, which is `null` in a capture of a build that did not record it, and `interfaces`), `devices_resumed`, `ready_sent` (the devices the instrument sent `ei_device.ready` for; 0 where every device was below version 3 of `ei_device` and in a capture of a build from before it was sent), `events_received`, and `closure` (`observed_as`, `how`, `after_handshake_ns`, `after_last_device_event_ns`), which is `null` when the connection was still open at the end of the window. |
| `capture probe` | `route` (`protocol`, `mechanism_id`, and `chosen_because`, which says why that capture route was taken), and the frame timing of that route's records, which names the protocol too. |
| `capture observe` | `route`, as for `capture probe`. For the portal route, `protocol` is `ScreenCast portal and PipeWire` and `mechanism_id` is `portal-screencast`. |
| `input routes` | `input`: The input function of the health summary of this capture, with its four routes, as `dsitell health` gives it. |
| `input witness` | What reached the window: `input_events`, `events_by_member`, `configures`, `first_configure_after_ns`, `surface_enters`, `activated`, `had_keyboard_focus`, `keyboard_enters`, `keyboard_leaves`, `pointer_entered`, `commits`, `marked_commits`, `frames_presented`, `presentation_clock_id`, `ended`. |
| `clipboard routes` | `clipboard`: The clipboard function of the health summary of this capture, with its three routes. |
| `clipboard observe` | `route` (`route`, and `chosen_because`), and what was watched: `routes` (the watchers' mechanism identifiers), `selections` (each with `record`, `route`, `selection`, `offer`, `cleared`, `mime_types`, `mime_types_unread` (why the mime types are not known, or `null`; such a selection is not `cleared`), `mime_types_signature` (for the portal route, the D-Bus signature the portal sent them with, `as` or `(as)`, or `null`), `session_is_owner`, `initial`, `seen_ns`), `reads` (each with `record`, `selection`, `mime_type`, `bytes`, `sha256`, `complete`, `ended` and its three times), `not_read`, `portal_clipboard_enabled`, and the two distributions `read_requested_to_first_byte` and `read_requested_to_ended`. |
| `output observe` | `outputs_described`: Each output as each interface describes it (`source`, `id`, `name`, `enabled`, `width`, `height`, `refresh_mhz`, `scale`, `logical_width`, `logical_height`, `modes`, `records`), an output two interfaces describe being listed twice. `outputs`: The outputs function of the health summary. |
| `audio observe` | `audio_described`: `nodes` (each with `record`, `id`, `name`, `media_class`, `role`, which is `sink`, `source`, `playback` or `recording`, `state` and `format`), `links` (record indexes), `default_sink` and `default_source` (`record`, `key`, `name`, `node`, which is `null` when the graph holds no node of that name, and `node_role`, which is `sink` for a default source that is a sink's monitor). `xrun_count`: The profiler's counter, or `null`. `audio`: The audio function of the health summary. |
| `audio stream` | `stream`: What the stream's records hold, which is the `listen` member of `dsitell audio` below: `stream` (the format offered and chosen, the node it was linked to, its states, its buffers and the delay PipeWire reported for it), `detector_record`, `listening`, `not_listening`, `expected` and `heard`. `audio`: The audio function of the health summary of this capture. In a build without the `pipewire` feature the command prints no capture: It ends with the error object, whose `kind` is `not_available`. |
| `session remote-desktop` | What the session bus shows of the draft interface: `names` (each name looked up, with `record`, `bus_name`, `named_by`, `has_owner` and `activatable`), `exported` (each interface under `org.freedesktop.RemoteDesktop1` an object exports, with `record`, `bus_name`, `path`, `interface`, and its `methods`, `properties` and `signals` as text), `root_interface_exported`, `root_properties` (each `name` and `value` as read) and `root_properties_not_read`, `session_desktop`, `session_entries` (each `.desktop` file with `record`, `path`, `value` and `read`), `differs_from_draft` (each `interface` and `what`), `draft_interfaces_not_seen`, and `draft` (the `url`, `commit`, `file`, `read_on` and `status` of the draft the differences were taken against). `remote-desktop-interface.md` says what this rests on. |
| `session logind`, `eis observe`, `input capture`, `observe` | None. The document is the capture. |

The frame timing's `buffer` (`width`, `height`, `format`) has `kind`, the kind of buffer the instrument
made for the frames (`shm` or `dmabuf`), only where the capture's record of the buffer says it; the member
is absent for a capture that does not. A `dmabuf` buffer also has `modifier`, the DRM format modifier
libgbm chose, as a number.

The figures `dsitell timing` gives of ext-image-copy-capture are named with `dmabuf` before their last part
for a capture whose frames were copied into DMA-BUFs: `ext_image_copy.dmabuf.request_to_ready`,
`ext_image_copy.cursor.dmabuf.ready_interval`, `glass.animation.ext_image_copy.dmabuf.presented_to_captured`,
`ext_image_copy.dmabuf.marker_read` and the rest. A figure is paired across captures by its name in
`dsitell compare` and `dsitell matrix`, so a figure of DMA-BUFs and one of shared memory are two rows, and
no difference is taken between them.

On ext-image-copy, the frame timing of `capture probe` has `presentation_times_left_out` when a frame's
presentation time was later than the arrival of the `presentation_time` record that carried it, which a
time on the monotonic clock the protocol names cannot be: How many such times `presentation_interval` left
out, with no interval taken across one. The member is absent when none was, and the text form prints the
count with the rule.

Where frames of more than one output were captured, the frame timing of `capture probe` has `outputs`: For
each output its `output_name`, `output_global`, `frames_requested`, `frames_ready` and `frames_failed`.
With `--window`, the frame timing has `window` (`title`, `app_id`, `identifier`, `asked_for` and
`toplevels_listed`), and the `summary` of `capture observe` has the same `window` and `windows_listed`, each
toplevel with `toplevel`, `title`, `app_id`, `identifier` and `closed`. With `--cursor`, both have `cursor`:
`session_opened`, `not_opened_because`, the counts `enters`, `leaves`, `positions` and `hotspots`,
`position_interval` as an interval series, `last_hotspot`, `frames_not_requested_because`, `frames`, the
frame timing of the cursor's own stream, and three members about what its frames were:
`frames_answered_per_second` (the ready events over the time from the first request to the last ready
event, which is a count over a time and no estimate from a median; `null` with fewer than two), `images`
(`hashed` and `not_hashed` frames, and of the hashed frames after the first, `same_as_before` and
`differing_from_before`, by the hash of each frame's bytes) and `frames_fit`, which is `ready_on_change`
(no frame held the bytes of the frame before: A compositor that makes a frame ready when the image
changes), `answered_without_change` (frames did: One that does not wait for a change) or `not_told` (fewer
than two frames were hashed). It is a reading of the counts, and nothing about a compositor is assumed.
Each of these members is absent when its flag was not given.

On the portal route, the `summary` of `capture probe` and that of `capture observe` have `negotiation`, the
negotiated format and the buffers as members a script can read without walking the records' typed trees.
Each is read from a record, and none is a verdict. `spa_format` is SPA's name for the pixel format the last
`Format` settled on (`BGRx`), `drm_fourcc` and `drm_format` the DRM code SPA's format has in DRM's table,
which is derived (`XR24`, `DRM_FORMAT_XRGB8888`) and absent for a format the build's table of the eight
8-bit RGB formats does not hold, and `modifier` the DRM format modifier the format is fixed on in
hexadecimal, with `modifier_name` when DRM's table names it. `buffer_kind` is the data type of every
buffer's first data block (`DmaBuf`, `MemFd`) or `mixed`, and `data_types` every type seen in any block of
any buffer. `data_blocks_per_buffer` lists how many data blocks the buffers had, each count once, and
`planes` is that count where every block of every buffer is a DMA-BUF and every buffer has as many, since
PipeWire gives each plane of a DMA-BUF its own data block; it is absent otherwise. `layouts` lists each way
the data blocks of a buffer were laid out and how many buffers had it (`buffers`, `data_blocks`), with for
each block its `data_type` (and `data_type_raw`), `chunk_offset` and `chunk_stride`; the chunk's size is
left out, since it moves with what the frame holds. The text report lists the first four. The member is absent
when no format was chosen and no buffer arrived. `capture probe`'s summary has it beside the figures it
had.

On the portal route, the `summary` of `capture probe` has `cursor` when the session asked for the cursor as
metadata (`--cursor-mode metadata`) or a buffer carried a cursor block: `asked_for` (the cursor mode, by the
portal's name), `buffers`, `with_metadata` (buffers that carried a cursor metadata block), `with_a_cursor`
(of those, the ones whose block names a cursor: Its `id` is not 0), `position_changes` with
`position_changes_with_a_frame` and `position_changes_alone`, `bitmaps`, `image_changes`, `hotspot_changes`,
`distinct_images` (by hash), `images_not_hashed`, `image_sizes`, `position_interval` as an interval series,
`estimated_position_rate_hz` and `position_to_frame`, a distribution or `null`. No member holds an image.

With `--read-markers`, the `summary` of `capture probe` and of `capture observe` also has `markers`: What
reading the buffers' pixels came to, which is the `reads` member of `dsitell glass` below. Without the flag
the member is absent. With `--markers`, the `summary` of `input witness` counts the commits that carry a
screen marker in `marked_commits`, which is 0 without the flag.

`dsisee check` adds a `health` member in place of `summary`: The health summary described below under
`dsitell health`, without the per-capture wrapper.

`--out <file>` writes the same document to a file, with or without `--json`.

A summary is the command's reading of its own records. It is never in their place, and `dsitell` does not
read it.

### A long run

With `--soak`, the commands that take it (`portal probe`, `input witness`, `capture observe` and `dsido
screen animate`) write their capture to the file named with `--out` as a stream, which `capture-format.md`
describes, and print no capture. The document on standard output is what the run came to:

```json
{
  "schema_version": "v1",
  "soak": {
    "file": "capture.jsonl",
    "ended": "ran_its_length",
    "records_written": 216431,
    "bytes_written": 81200344,
    "size_cap_bytes": 4294967296,
    "asked_ms": 1800000,
    "ran_ns": 1800412000000,
    "by_member": [ ["capture_output", 108210], ["machine_state", 2], ["ready", 108209] ],
    "machine": { "...": "what was spent between the two readings, as under dsitell timing below" }
  }
}
```

`ended` is the word of the stream's closing line: `ran_its_length`, `size_cap`, `cut_short`, `fell_short`
or `until_file`.
`write_error` is present, with the system's message, when the file could not be written to its end.
`machine` is what the machine and the process at the Wayland socket spent from the reading at the start
of the run to the one at its end, with the members `dsitell timing` gives it; its `from.record` and
`to.record` are the first and the last record of the file. It is absent when the file could not be
written to its end.

## dsitell

### `health`

One document with a summary per capture.

```json
{
  "schema_version": "v1",
  "fail_on_absent": false,
  "captures": [
    {
      "source": "capture.json",
      "tool": "dsisee",
      "tool_version": "0.1.0",
      "timestamp": "2026-11-22T19:03:27.440871902+00:00",
      "records": 83,
      "overall": { "state": "present", "examined": 5, "not_examined": 3, "assumed": 0 },
      "functions": [
        {
          "function": "session",
          "name": "Session",
          "state": "working",
          "statements": [
            { "text": "XDG_SESSION_TYPE is `wayland`", "records": [1], "dissectors": [] }
          ],
          "routes": []
        },
        {
          "function": "input",
          "name": "Input",
          "state": "present",
          "statements": [],
          "routes": [
            {
              "route": "libei_portal",
              "name": "libei through the RemoteDesktop portal",
              "state": "present",
              "has_dissector": true,
              "statements": [
                {
                  "text": "the portal exports RemoteDesktop version 2, which has ConnectToEIS; the method was not called",
                  "records": [46],
                  "dissectors": []
                }
              ]
            }
          ]
        }
      ],
      "findings": [
        {
          "id": "SES-002",
          "severity": "notice",
          "title": "A graphical login session is locked",
          "statement": "logind reports session 2 as locked",
          "records": [11],
          "dissectors": [],
          "header": [],
          "explanation": "...",
          "action": "Unlock the session and take the capture again."
        }
      ]
    }
  ]
}
```

`source` is the file's path as given, or `standard input`.

With `--animation <capture>` each summary has one more member, `run_counted_within`: The span the
findings of the run (`SOAK-001`, `SOAK-002`) counted lengths in, as `from_ns` and `until_ns` on the
instrument's clock, the first and the last commit of that capture's animation, and `basis`, which says so
in words and names the file. Without the flag the member is absent.

A capture that holds a watch of the display session (`session-state` records) has one more member,
`session_during_run`: What the watch says, in the form given under `timing --series` below. It is absent
for a capture with no watch, which says nothing of the session either way.

`overall.state` is the worst state among the functions that were examined, in the order `working`,
`present`, `absent` and `tried_failed` (equal), `broken`. It is `null` when no function was examined. `not_examined` and `assumed` count
the functions in those two states; they never enter `overall.state`.

`functions` always has eight entries in this order: `session`, `compositor_and_protocols`, `portal`,
`capture`, `input`, `clipboard`, `audio`, `outputs`.

| `state` | Meaning |
|---|---|
| `working` | An observation shows it working. |
| `present` | The pieces are there, and nothing exercised them. |
| `absent` | It was looked for and is not there. This is a claim about the desktop and is given only on evidence: A bus name that is neither owned nor listed by D-Bus as activatable, a global the registry does not hold, an interface a running portal does not export. |
| `broken` | An observation shows a failure. |
| `not_examined` | Nothing looked, or what looked could not tell. The statements say why: A dissector did not run, the instrument had no display to ask, or a service was not running that D-Bus can start on demand, in which case the reason is "not running; D-Bus can start it on demand; `--wake-portal` has dsisee do so". |
| `tried_failed` | A route was tried and the instrument could not carry the attempt through: A buffer it had to make for the route (`--buffers dmabuf` of `capture observe`) was not made, at the step and for the reason the statements give. A summary of a build from before 2026-12-15 gave `not_examined` for such a route. It is not a claim about the desktop, raises no finding, and counts in `overall.state` beside `absent` (the same badness). |
| `assumed` | The only basis is the built-in table. The statement says so and gives the table's stated basis. |

A statement's `records` are indexes into the capture's `records`, counted from zero. Its `dissectors` are
the `mechanism_id`s of dissectors whose listed outcome the statement reports, which is what a statement
about something that was not examined rests on. A statement with neither is about the toolkit itself, for
example that a capture lists no dissector for what the statement is about.

`capture`, `input`, `clipboard`, `audio` and `outputs` have `routes`. The routes of `capture` are
`ext_image_copy_capture`, `screen_cast_portal` and `wlr_screencopy`; those of `input` are `libei_portal`,
`wlr_virtual_input`, `kernel_uinput` and `input_capture_portal`; those of `clipboard` are
`ext_data_control`, `wlr_data_control` and `portal_clipboard`; those of `audio` are `pipewire_playback` and
`pipewire_recording`; and those of `outputs` are `wl_output`, `kde_output_device`,
`wlr_output_management`, `mutter_display_config`, `kscreen` and `kde_output_management`. The route
`kde_output_device` is read from either of the two interfaces KWin hands its devices out through, and a
statement of it names the one the capture's records came through. The route `kde_output_management` is
decided by the registry and, in a capture `dsido output set` wrote on KWin, by what the driver
`set-kde-output` did; the drivers `set-wlr-output` and `set-mutter-display-config` are read under
`wlr_output_management` and `mutter_display_config`.
A route with `has_dissector` false is listed so that it is not
forgotten and does not enter the function's state. A function with routes is `broken` when a route was
exercised and failed. Otherwise its best route decides. It is `absent` only when every route with a
dissector was looked at and none is there.

The state of `input` is decided by `libei_portal` and `wlr_virtual_input`, the two routes a program of the
session's user injects through, and by either of the other two when it was exercised, which is when its
state is `working` or `broken`. The uinput node being there, or the portal exporting InputCapture, does not
by itself make `input` present: The first needs rights the session's user lacks, and the second is the other
direction. A route of `input` becomes `working` when a capture `dsido` wrote holds steps sent through it,
and `broken` when its injector's outcome is failed or timed out.

A `clipboard` route is `present` when its manager is advertised, or when the portal exports Clipboard with
RemoteDesktop; `working` when its watcher read the selections, its driver set one, or a portal session was
started with the clipboard enabled; and `broken` when one of them was reached and failed, or the portal
started a session with the clipboard not enabled. `audio` is read from the PipeWire graph: A route is
`working` when the graph is running a device of that direction, `present` when it holds one that is idle
or suspended, `absent` when the graph was read and holds none, and `not_examined` when the graph was not
read. The playback route is also decided by the two audio streams, where a capture holds their records:
It is `working` when buffers arrived on a stream on a sink's monitor, or when the graph took the buffers
of every marker the play stream wrote, and `broken` when either stream failed, when the stream on the
monitor was connected and no buffer arrived, or when it was told how many markers to expect and heard
fewer. A sink the graph's own record shows in its error state stays `broken` whatever a stream delivered.
Playback decides the function's state, and recording only when there is no sink. An `outputs` route
is `working` when its interface described an output with a current mode, or a change through it was
answered with `succeeded`, and `broken` when it described none, when an applied change failed, or when an
output was not put back.

`also_looked_for` lists what is looked for beside the functions: Each entry has `id`, `name`, `state` and
`statements`. Its state is `present`, `absent` or `not_examined` and never another (`not_examined` also when no name has an owner and D-Bus lists one as activatable, since what that service would export was not read), and it decides no
function's state, enters no overall state and raises no finding. There is one entry,
`remote_desktop_server_interface`: Whether an object exports the draft interface
`org.freedesktop.RemoteDesktop1`. A summary an older build stored has no such member. `compare` and `matrix`
carry these entries as rows whose `function` is `also_looked_for`.

A finding's `id`, `severity`, `title`, `explanation` and `action` come from the catalog (`findings.md`).
`statement` says what this capture shows. `header` names members of the capture header a finding rests on,
for a finding about the capture itself. `action` is `null` when there is nothing to do.

### `timing`

```json
{
  "schema_version": "v1",
  "clock": { "machine_id": "6d1f...", "boot_id": "0c7a1e52-...", "instrument_clock_id": 1 },
  "captures": [
    { "source": "capture.json", "tool": "dsisee", "tool_version": "0.1.0", "records": 111 }
  ],
  "durations": [
    {
      "name": "ext_image_copy.request_to_ready",
      "count": 3,
      "min_ns": 15923000,
      "median_ns": 16233000,
      "p95_ns": 16543000,
      "p99_ns": 16543000,
      "max_ns": 16543000,
      "jitter_ns": 253113.9,
      "clock": "instrument_arrival",
      "basis": "measured",
      "waits_for_person": false,
      "about": "from a capture request to that frame's ready event"
    }
  ],
  "rates": [
    {
      "name": "pipewire.estimated_cycles_per_second",
      "per_second": 46.875,
      "basis": "estimated",
      "derived_from": "pipewire.driver.signal_interval",
      "about": "the graph's cycle rate; not a frame rate"
    }
  ],
  "refused": [
    {
      "name": "ext_image_copy.presentation_to_ready",
      "reason": "its start (`presentation`) is on the compositor_monotonic clock and its end (`observed`) on the instrument_arrival clock, and a duration across two clocks is not computed"
    }
  ]
}
```

Every entry of `durations` has the same members. Percentiles use the nearest rank. `jitter_ns` is the
population standard deviation. An entry with a `count` of 1 is one measured length. `clock` is the clock both
stamps of every length in the entry were read from. `basis` is `measured` for those, and `estimated` for the
two entries that hold lengths PipeWire reported about a stream, whose `clock` is the one the report is on. `waits_for_person` marks time somebody took to answer a
permission dialog, which belongs in no latency figure.

| `name` | What it is | Clock |
|---|---|---|
| `capture.window` | The whole capture, from the instrument starting to observe until it stopped. | `instrument_arrival` |
| `instrument.process_cpu` | CPU time the instrument's own process had used when the capture closed. | `process_cpu_time` |
| `dissector.<mechanism_id>` | From one dissector being started until it returned. | `instrument_arrival` |
| `portal.frontend_activation` | From the instrument asking D-Bus to start the portal until D-Bus answered. Present only when `--wake-portal` or `--wake-services` started it. | `instrument_arrival` |
| `kscreen.service_activation`, `mutter_display_config.service_activation` | From the instrument asking D-Bus to start the desktop's display configuration service until D-Bus answered. Present only when `--wake-services` started it. | `instrument_arrival` |
| `eis.open.<step>` | One step of opening the libei connection. `eis.open.start` waits for a person. `eis.open.activate_portal` is there only when the portal was not running and the dissector had D-Bus start it. | `instrument_arrival` |
| `eis.open.working_total` | The steps that did not wait for a person, added up. | `instrument_arrival` |
| `eis.handshake_to_seat`, `eis.handshake_to_first_device`, `eis.handshake_to_first_resume` | From the end of the libei handshake to the compositor announcing the first seat, announcing the first device, and resuming the first device, which is when input can first be sent. One that never came has no line. | `instrument_arrival` |
| `ext_image_copy.request_to_ready` | From a capture request to that frame's ready event. | `instrument_arrival` |
| `ext_image_copy.ready_interval` | Between successive ready events. | `instrument_arrival` |
| `ext_image_copy.presentation_interval` | Between successive presentation times. A time later than the arrival of the record that carried it is left out, and no interval reaches across it (see `left_out`, below). | `compositor_monotonic` |
| `wlr_screencopy.request_to_ready` | From a `capture_output` request to that frame's ready event. | `instrument_arrival` |
| `wlr_screencopy.ready_interval` | Between successive ready events. | `instrument_arrival` |
| `wlr_screencopy.presentation_interval` | Between the times successive ready events carry. The protocol says this time "may have an arbitrary offset at start" and names no clock, so none is left out. | `compositor_monotonic` |
| `portal_screencast.open.<step>` | One step of opening the screen cast session through the portal. `portal_screencast.open.start` waits for a person. `portal_screencast.open.activate_portal` is there only when the portal was not running and the dissector had D-Bus start it. | `instrument_arrival` |
| `portal_screencast.open.working_total` | The steps that did not wait for a person, added up. | `instrument_arrival` |
| `portal_screencast.start_to_first_buffer` | From the portal answering `Start` to the first buffer of the screen cast arriving. | `instrument_arrival` |
| `portal_screencast.buffer_interval` | Between successive buffers of the screen cast, as they arrived. | `instrument_arrival` |
| `portal_screencast.pts_interval` | Between the `pts` values the producer stamped successive buffers with. | `compositor_monotonic` |
| `portal_screencast.cursor.position_interval` | Between successive buffers of a screen cast whose cursor position differs from the buffer before. For a cast asked for the cursor as metadata. | `instrument_arrival` |
| `portal_screencast.cursor.image_interval` | Between successive buffers that carried a cursor image other than the one before, by its size, hotspot or hash. | `instrument_arrival` |
| `portal_screencast.cursor.position_to_frame` | From a buffer that carried a new cursor position and no frame (its first chunk holds no bytes) to the next buffer that carried a frame. As long as the screen stays unchanged, and no latency. | `instrument_arrival` |
| `portal_screencast.cursor.motion_to_position` | With a `dsido` capture of a pointer motion and a cast of the same machine and boot: From the `motion` or `motion_absolute` step being requested to the first buffer after it whose cursor position differs. A motion no such buffer followed before the next motion was requested has no length. | `instrument_arrival` |
| `inject_eis.open.<step>`, `inject_eis.open.working_total` | The steps of opening the libei connection `dsido eis inject` sent through, as for `eis.open`. | `instrument_arrival` |
| `inject_eis.request_to_sent`, `inject_wlr.request_to_sent`, `inject_kernel.request_to_sent` | From an injected step being requested to its having been written, on that route. Each route has its own name and they are never pooled. | `instrument_arrival` |
| `input_capture.open.<step>`, `input_capture.open.working_total` | The steps of opening the InputCapture session. The step that waits for a person is `create_session` in version 1 of the interface and `start` from version 2. | `instrument_arrival` |
| `pipewire.driver.signal_interval` | Between successive signals of the busiest driver. | `kernel_monotonic` |
| `pipewire.follower.signal_to_awake`, `pipewire.follower.awake_to_finish` | The busiest follower's wake and work times. | `kernel_monotonic` |
| `audio.monitor_stream.buffer_interval` | Between successive buffers of a stream on a sink's monitor, as they arrived. | `instrument_arrival` |
| `audio.monitor_stream.stream_time_interval` | Between the times of that stream's successive time reports (`pw_time.now`). | `kernel_monotonic` |
| `audio.play_stream.buffer_interval` | Between successive requests of the graph for a buffer of the stream that plays the marker. | `instrument_arrival` |
| `audio.play_stream.requested_to_written` | From the graph asking that stream for a buffer to the buffer being handed back filled. | `instrument_arrival` |
| `audio.monitor_stream.reported_delay`, `audio.play_stream.reported_delay` | The delay PipeWire reported for the stream (`pw_time.delay`), converted from ticks at the rate the same report gave: With every buffer of the monitor stream, and with each buffer of the play stream that began a marker. Their `basis` is `estimated`: They are PipeWire's figures and not differences of two stamps. | `kernel_monotonic` |
| `audio.played_to_heard` | From the buffer that begins a marker being handed to the graph to the marker's first frame arriving on the monitor. Present when the captures hold both streams. Each length is uncertain by one buffer period of the monitor stream, which `dsitell audio` gives. | `instrument_arrival` |

| `<session>.open.start_with_token` | The `Start` of a portal session that sent a restore token, for `eis.open`, `portal_screencast.open` and `inject_eis.open`. A session that sent none has `<session>.open.start`, which is the wait for the dialog. The two are never pooled. `waits_for_person` is false when the `Start` was answered in under one second, which is read as no dialog having been shown; that threshold is an assumption of this tool, stated with the findings `PORTAL-009` and `PORTAL-010`. It is never added to `working_total`. | `instrument_arrival` |
| `portal_screencast.start_answered_to_output_appeared` | For a session that asked for a virtual monitor: From the portal answering `Start` to a new `wl_output` global being announced. | `instrument_arrival` |
| `portal_screencast.output_appeared_to_start_answered` | The same the other way round, for an output that was announced before `Start` was answered. | `instrument_arrival` |
| `portal_screencast.close_answered_to_output_removed` | From the session's `Close` being answered to the removal of a `wl_output` global that appeared during the session. | `instrument_arrival` |
| `output.test_to_answered`, `output.apply_to_answered`, `output.restore_to_answered` | From a configuration of `dsido output set` being asked to the desktop's answer, on any of the three routes. KWin's has no test. | `instrument_arrival` |
| `output.apply_to_head_event`, `output.apply_to_done` | wlr-output-management: From an apply or a restore to the first head event of the new state, and to the manager's `done`. | `instrument_arrival` |
| `output.apply_to_monitors_changed` | GNOME: From an apply or a restore to Mutter's `MonitorsChanged`. | `instrument_arrival` |
| `output.apply_to_device_event` | KWin: From an apply or a restore to the first `kde_output_device_v2` event of the new state, which KWin sends before its answer. | `instrument_arrival` |
| `output.apply_to_wl_output_event`, `output.apply_to_cast_format`, `output.apply_to_capture_buffer_size` | With the capture of a watcher or of a capture that ran meanwhile: From an apply or a restore to the first `wl_output` or `xdg_output` event an independent client received, to a screen cast's stream settling on a format again, and to a capture protocol asking for a buffer of another size. | `instrument_arrival` |

An entry is present when the capture has the records for it.

The text form adds, where a `Start` was timed with a restore token, a section that sets it beside the
`Start` through the dialog of the same kind of session, when the captures hold one.

The three capture routes have their own names and are never pooled: A frame copied on request through a
Wayland protocol and a buffer a compositor sent when the screen changed are different things to time. The
`portal_screencast.` buffer lines are present only for a capture that holds `buffer` records, which a build
without the `pipewire` feature does not write.

`rates` are one second divided by the median of the entry named in `derived_from`. Their `basis` is always
`estimated`. They are `ext_image_copy.estimated_capture_rate`, `wlr_screencopy.estimated_capture_rate`,
`portal_screencast.estimated_buffer_rate` (from `portal_screencast.buffer_interval`: The rate buffers
arrived at, which is not the output's refresh rate, since a compositor sends none while nothing changes),
`portal_screencast.cursor.estimated_position_rate` (from `portal_screencast.cursor.position_interval`: How
often a buffer brought a new cursor position while the pointer moved, which follows the pointer's own
motion and is no rate of the display) and `pipewire.estimated_cycles_per_second`.

`machine` is present when a capture's `machine_state` records hold processor times, with one entry for
each such capture and never one pooled over several:

```json
"machine": [
  { "source": "capture.json",
    "from": { "record": 0, "when": "start", "arrival_ns": 5100000060000 },
    "to": { "record": 4521, "when": "end", "arrival_ns": 5120004060000 },
    "readings": 2,
    "elapsed_ns": 20004000000,
    "clock_ticks_per_second": 100,
    "compositor_found_by": "connection_peer",
    "compositor_process": { "pid": 1423, "comm": "cosmic-comp", "user_ticks": 1290, "system_ticks": 310,
                            "seconds": 16.0, "of_one_processor": 0.7998 },
    "machine": { "steal_ticks": 12, "total_ticks": 16003, "steal_share": 0.00075,
                 "user_ticks": 1900, "system_ticks": 100, "idle_ticks": 13991, "iowait_ticks": 0 } }
]
```

Each figure is the last reading of the capture less the first, by arrival, and `from` and `to` are the
two records it rests on. `readings` counts every reading the capture holds, those at an interval
included. `compositor_process` is the process the capture's last reading names, by its number and the name
its stat file gave. `compositor_found_by` says how the capture found it: `connection_peer`, the holder of
the server end of the instrument's own Wayland connection; `listening_holder`, the holder of the listening
Wayland socket, with `why_not_connection_peer` saying why no holder of the server end was taken; or
`socket_creator`, the process that made the socket, which `SO_PEERCRED` names, with
`why_not_connection_peer` and `why_not_listening_holder` saying why no holder of either was taken. Where
it is the socket's creator and a wrapper made the socket, it is the wrapper. `socket_creator` is present
only where the process was found as a holder and the socket was made by another process, which it names.
All of these are absent for a capture of a build from before the search, whose process is the socket's
creator, and `why_not_listening_holder` for one from before the listening socket's lookup. `seconds` is the two
tick counts together over `clock_ticks_per_second`, and `of_one_processor` those seconds over
`elapsed_ns`; both are absent when the two readings do not hold one tick rate. `machine` is all
processors together, and `total_ticks` the ticks of the eight states that are all of a processor's time.
A figure that cannot be given is absent, and `compositor_process_not_given` or `machine_not_given` says
why: One reading only, a value that was not read, two readings of two processes, or a counter that is
lower at the end. Nothing here is a verdict, and no finding rests on it.

`streams` is present for a capture of a screen cast and lists, for each such capture, how its stream was
negotiated, read from the records: `source`, `node_id`, `states` (each state the stream entered), `negotiation`
(as in the `summary` of `dsisee capture observe`), `format_history` (each `Format` the stream was handed, with
`format`, `width`, `height`, `modifier` where fixed and `modifier_open` where it was still a choice) and
`renegotiations`, how many times a `Format` changed the pixel format or the size from the one before it, and,
for a run that held buffers (`--hold-buffers`), `held`: Each release with `held`, `asked`, `hold_for_ms`,
`held_for_ns`, `none_arrived_for_ns`, `returned_meanwhile` and `why`, as the `buffers_released` record says
them.
Fixing the modifier of the format that was offered is not a renegotiation. The text form prints it as a
`Stream of` part under the rates.

`refused` lists each duration that was asked for and not computed because its two stamps are on different
clocks: `ext_image_copy.presentation_to_ready`, `wlr_screencopy.presentation_to_ready`,
`portal_screencast.pts_to_arrival` (unless it is computed, below) and `audio.monitor_stream.stream_time_to_arrival`,
from the time of a buffer's time report to the buffer's arrival.

`portal_screencast.pts_to_arrival`, a frame's age when the instrument had it, is computed on the check that
makes two clock names one clock (below), where the capture holds a `presentation_clock` record of the
portal-screencast dissector whose `clock_id` is the `instrument_clock_id` of the capture's header, on one
machine and boot. A buffer's `pts` names no clock, so it is read as a time on the clock the compositor named
for its presentation times, which a producer that stamps buffers with the compositor's presentation time
satisfies and this figure does not show. A `pts` later than the arrival of its own buffer cannot be on that
clock, is left out and counted (`left_out`), and a capture that names another clock, names none or is of an
earlier build is listed under `refused` with why.

One kind of duration with two clock names is computed, in one case. Given the captures of an
input-to-pixels measurement together, the report holds the figures of `dsitell glass` as
`glass.animation.<route>.<figure>` and `glass.input.<route>.<figure>`. Two of them have the time the
compositor says a frame was presented at one end: `committed_to_presented` and `presented_to_captured`.
They are computed when the compositor named, with `wp_presentation`'s `clock_id` event, the clock id that
the header of each capture involved gives as `instrument_clock_id`, and the captures name one machine and
one boot. Such an entry has two more members: `one_clock`, an object with the `clock_id` the check was
made on, and `rests_on`, the check in words. No other entry has them. In every other case the two are
listed in `refused`, and the reason ends with why the two clocks were not taken for one: The compositor's
clock id is not recorded, a header does not record the instrument's, the two ids differ, or the captures
are of two machines or boots.

A time of the compositor's that is said to be on `CLOCK_MONOTONIC` is held to one rule before any entry
uses it: It cannot be later than the instrument's arrival stamp of the record that carried it, which is
read from `CLOCK_MONOTONIC` of the same machine after the time was sent. The times held to it are those of
ext-image-copy-capture-v1 (`presentation_time`, whose protocol names the system's monotonic clock) and the
`presented` times of a witness or an animation whose `clock_id` is the instrument's clock (1). A time that
is later was read from another clock (cosmic-comp 1.0.0 sent the wall clock for frames with no damage), and
is left out of every entry built on it: `ext_image_copy.presentation_interval` (and its cursor and DMA-BUF
forms), `animation.presented_interval`, and the two `glass.` entries that end or begin at the
compositor's time. No interval reaches across a time left out. Such an entry has `left_out`, an object
with `count` and `reason` (the count and the rule in words); it is absent when nothing was left out. An
entry every time of which was left out has no line and is listed in `refused` with the same words. The
finding `CAP-015` says the same in `dsitell health`.

With several captures, `durations` pools the lengths of all of them and `captures` lists each. The command
refuses, with exit code 2, unless every capture has the same `machine_id` and `boot_id`.

With `--series <figure>` the document is one figure of one capture over time, in place of the above:

```json
{
  "schema_version": "v1",
  "source": "soak.jsonl",
  "figure": "wlr_screencopy.ready_interval",
  "about": "between successive ready events",
  "bucket_ns": 10000000000,
  "window_start_ns": 5100000000000,
  "window_ns": 110360065000,
  "whole": { "count": 314, "min_ns": 250000000, "median_ns": 250000000, "p95_ns": 500000000,
             "p99_ns": 500000000, "p99_9_ns": null, "max_ns": 3000000000, "jitter_ns": 192020117.3 },
  "over": [ { "threshold_ns": 2500000000, "basis": "10 times the median", "count": 1 } ],
  "longest": [ { "offset_ns": 73000000000, "length_ns": 3000000000, "record": 482 } ],
  "buckets": [ { "index": 0, "offset_ns": 0, "count": 38, "median_ns": 250000000, "p95_ns": 250000000,
                 "max_ns": 250000000 } ],
  "rate": { "first_per_bucket": 40.0, "last_per_bucket": 20.0, "buckets_each": 2, "fell": true },
  "span": null,
  "first_bucket_covers_ns": null,
  "last_bucket_covers_ns": 360065000,
  "stream": { "closed": true, "ended": "ran_its_length", "asked": { "...": "as in the stream's first line" },
              "records_read": 632, "torn_last_line": false },
  "records_read": 632
}
```

| Member | Meaning |
|---|---|
| `whole` | The figure over the whole capture, or `null` when the capture holds no length of it. `p99_ns` is `null` under 100 lengths and `p99_9_ns` under 1000. |
| `over` | For each threshold, the count of lengths longer than it. `basis` says whether the threshold was `given with --over` or is the stated multiple of the median, which is the one threshold when none was given. |
| `longest` | The five longest lengths: `offset_ns` from the start of the capture's window to the end of the length, and the index of the `record` that ended it. |
| `buckets` | One entry for each bucket of `bucket_ns`, from the start of the window to the last length, empty ones included. A length is counted in the bucket it ended in. `median_ns`, `p95_ns` and `max_ns` are `null` for a bucket with a `count` of 0. |
| `rate` | The median count of the first quarter of the whole buckets and of the last. The first bucket and the one the window ended in are not whole and are left out. `fell` is true when the last is under 80 percent of the first. `null` with fewer than eight whole buckets. |
| `span` | `null` when every length was counted. With `--from`, `--until` or `--animation`, the span outside which none was: `from_offset_ns` and `until_offset_ns` from the start of the capture's window (`null` for a bound that is open, 0 for a start before the capture's own), `basis` (where the bounds come from, in words: Given on the line, or the time in which the animation of the capture named was presenting, from its first commit to its last), and `left_out_before` and `left_out_after`, the lengths that began before the span and that ended after it. A length is counted when it began at or after the start and ended at or before the end. With a span, `whole`, `over`, `longest`, `buckets` and `rate` are of the lengths inside it, and the first bucket listed is the one the span begins in. |
| `first_bucket_covers_ns`, `last_bucket_covers_ns` | How much of the first and of the last bucket listed is covered, when that is less than `bucket_ns`: The span began inside the first, or the run or the span ended inside the last, so its count is not that of a whole bucket. `null` for a bucket that is whole, and also where nothing says when the run ended (a stream with no closing line and no span's end). |
| `stream` | What the capture says of its stream, or `null` for a capture written as one document. |
| `left_out` | Absent when nothing was left out. For `animation.presented_interval`, the presented times left out since they are later than the arrival of their record, which a time on the clock the compositor named cannot be: `count` and `reason`, as in `dsitell timing`. The interval such a time would have closed and the one it would have opened are not counted. |
| `session` | Absent for a capture with no watch of the display session (no `session-state` records). Otherwise `seen`, what the watch says (below); `lengths_while_away`, how many lengths of the figure reached into a span in which the session was locked, idle, not active or had an output switched off; `excluded`, whether `--exclude-locked` left those out of everything the document counts; and `rate_fell_while_away`, for a rate that fell, whether the session was so in the part of the run it fell in (`null` when the rate did not fall). |

Three members are added to the above where the capture holds a watch. An entry of `over` has
`count_while_session_away`, how many of the lengths over the threshold reached into such a span (absent
with `--exclude-locked`, when none is counted). An entry of `longest` has `while_session_away`, present
and true for a length that did. `rate` has `last_part_from_offset_ns`, where the last quarter of the whole
buckets begins.

What a watch says of a session, as `seen` here, `session_during_run` of `health` and `session.seen` of
`glass` have it:

| Member | Meaning |
|---|---|
| `watched` | `state`: `followed`; `not_followed`, with the `reason` the watch gives; or `not_in_capture`. |
| `found_by` | How the session that was followed was found, as its record has it: `compositor_pid`, `display_session`, `graphical_session_on_seat` or `pid`. `null` when none was found. |
| `which` | `display`, or `instruments_own` for a session found by `pid`: The session of the instrument's own process, which is the display session only when the command was started inside it. `null` when none was found. |
| `followed` | The session that was followed, as its start record names it: `session_id`, `kind` (logind's `Type`), `seat` (empty for a session on no seat) and `remote`, each `null` where the record does not hold it, as in a capture of a build from before 2026-11-28. `null` when none was found. |
| `instrument_session` | The instrument's own session in the same four members, where the capture holds an `instrument_session` record: The command was started from outside the display session. `null` otherwise. |
| `away` | Each span in which the session was locked, idle, not active or had an output switched off: `from_ns` and `until_ns` on the instrument's clock, `from_offset_ns` and `until_offset_ns` from the start of the capture's window (`until` is `null` for a span that had not ended at the last record of the watch), `why` (`locked`, `idle`, `not_active`, `output_off`, everything that was so at some time in the span), `from_the_start`, true when it was so when the watch began, and the `records` that began, widened and ended it. |
| `output_power_not_read` | Why the power of the outputs was not watched, or `null`. |
| `inhibitors` | Each idle inhibitor the capture's own command asked for: `interface`, `held`, `from_ns` and `until_ns` for one that was held, `answered` and its `record`. |
| `inhibitors_running` | A line for each inhibitor another command of the toolkit was holding when the watch began. |

### `bundle`

The bundle goes to the `--out` file. It is a capture (`capture-format.md`) in which private values are
replaced by placeholders, with two members added: `redaction`, as below, and `health`, the health summary of
the redacted capture with the members `overall`, `functions` and `findings` described above.

Standard output gets a short document:

```json
{
  "schema_version": "v1",
  "bundle": "bundle.json",
  "source": "capture.json",
  "records": 83,
  "redaction": {
    "replaced": [
      { "kind": "login_name", "placeholder": "<user-ID>", "distinct": 1, "replacements": 3, "left_inside_longer_words": 0 }
    ],
    "left_inside_longer_words": 0,
    "kept": [ "the boot identifier, so that bundles from one boot can be told from others" ]
  }
}
```

`replaced` always has fifteen entries, one per kind and in this order, including those with nothing found,
and a sixteenth, `app_id`, when `--redact-app-ids` was given:

| `kind` | Placeholder |
|---|---|
| `login_name` | `<user-ID>` |
| `user_id` | `<uid-ID>` |
| `group_id` | `<gid-ID>` |
| `host_name` | `<host-ID>` |
| `machine_id` | `<machine-id-ID>` |
| `home_directory` | `<home-ID>` |
| `session_id` | `<session-ID>` |
| `bus_name` | `<bus-ID>` |
| `output_id` | `<output-id-ID>` |
| `mac_address` | `<mac-ID>` |
| `ipv4_address` | `<ipv4-ID>` |
| `ipv6_address` | `<ipv6-ID>` |
| `mail_address` | `<mail-ID>` |
| `window_title` | `<title-ID>` |
| `media_title` | `<media-title-ID>` |
| `app_id` | `<app-id-ID>` |

`distinct` is how many different real values were found and `replacements` how many places one was replaced
in. `left_inside_longer_words` counts places where a learned value still occurs and was left as it is: A
login name, host name, machine identifier, home directory, output identifier, address, window title or
application identifier as part of a longer word, and a stream's title of several words outside the three
fields it is replaced in. It is counted over the texts the redaction searches, outside every placeholder,
and never for a user, group or session identifier or a bus name, which are small numbers. The member of
the same name beside `replaced` is the sum over all kinds; when it is not zero, the last line of the text
output begins with `LOOK THESE OVER`. `kept` lists what the bundle deliberately still holds. Without
`--redact-app-ids` its last entry names the application identifiers of the windows a capture taken with
`--window` lists, and the flag that replaces them.

A window title and an application identifier are learned from the `toplevel.title`, `toplevel.app_id` and
`create_source` records of the `ext-image-copy` mechanism and from nowhere else, so a `title` in another
record is no window's. The toolkit's own two windows are left as they are.

`ID` stands for the tag of the value replaced: Eight or more hexadecimal digits of a keyed SHA-256, so
that equal values have equal placeholders and different values different ones. `capture-format.md` says
what each kind is keyed with under "Placeholders in a redacted copy".

In a bundle, a field that held a numeric identifier (`uid`, `gid`, `effective_uid`) holds the placeholder
as a string, and a list of them (`groups`) a string for each. The health summary of a bundle is read from
the redacted capture, so a statement that rests on such a number (whether a user may open `/dev/uinput`)
says that the number was not read.

### `compare`

```json
{
  "schema_version": "v1",
  "fail_on": ["health", "timing"],
  "failing": true,
  "baseline": { "source": "before.json", "tool": "dsisee", "tool_version": "0.1.0", "timestamp": "...", "records": 165,
                "desktop": { "compositor": "Sway", "version_output": "1.11", "process": "sway",
                             "xdg_current": "sway:wlroots", "session_type": "wayland" },
                "taken_under": "the machine's state was not recorded (it is recorded by a command that records for a window, by a run with --soak and by `dsido load`)",
                "machine": [] },
  "candidate": { "...": "the same members" },
  "clocks": "one_machine_two_boots",
  "clocks_statement": "The captures name one machine and two boots. ...",
  "environment": [ { "fact": "compositor version output", "baseline": "1.11", "candidate": "1.12", "differs": true } ],
  "dissectors": [ { "mechanism": "pipewire-profiler", "baseline": { "status": "ran", "record_count": 18 },
                    "candidate": { "status": "not_available", "record_count": 0 }, "differs": true } ],
  "advertised": [
    { "what": "Wayland globals", "mechanism": "wayland-registry", "baseline_looked": true, "candidate_looked": true,
      "not_compared": null,
      "rows": [ { "interface": "zwlr_layer_shell_v1",
                  "baseline": { "version": 4, "version_not_read": null, "count": 1 },
                  "candidate": { "version": 3, "version_not_read": null, "count": 1 },
                  "change": "version_lowered" } ] }
  ],
  "portal_capabilities": [ { "interface": "org.freedesktop.portal.ScreenCast", "property": "AvailableSourceTypes",
                             "baseline": "1 (monitor)", "candidate": "3 (monitor, window)", "differs": true } ],
  "health": [ { "function": "input", "route": "wlr_virtual_input", "name": "...", "baseline": "present",
                "candidate": "absent", "change": "worse" } ],
  "findings": { "gained": [ { "id": "ENV-001", "severity": "notice", "title": "...", "statement": "..." } ],
                "lost": [], "in_both": ["PORTAL-002"] },
  "timing": [ { "name": "ext_image_copy.request_to_ready", "clock": "instrument_arrival", "basis": "measured",
                "baseline": { "count": 8, "min_ns": 16222000, "median_ns": 16842000, "p95_ns": 18392000,
                              "p99_ns": 18392000, "max_ns": 18392000, "jitter_ns": 710235.5 },
                "candidate": { "...": "the same members" },
                "across": "one_machine_two_boots", "not_compared": null,
                "median_difference_ns": 8400000, "median_ratio": 1.4988,
                "p95_difference_ns": null, "p99_difference_ns": null } ],
  "portal_start": [ { "session": "portal_screencast.open",
                      "baseline_with_dialog": { "count": 1, "median_ns": 6240000000, "...": "as a timing figure" },
                      "baseline_with_token": null, "candidate_with_dialog": null,
                      "candidate_with_token": { "count": 1, "median_ns": 212000000, "...": "as a timing figure" },
                      "with_token_median_difference_ns": null } ],
  "timing_refused": [ { "name": "ext_image_copy.presentation_to_ready", "capture": "both", "reason": "..." } ],
  "timing_policy": { "threshold_percent": 25.0, "min_count": 5 },
  "regressions": [ { "class": "timing", "what": "ext_image_copy.request_to_ready: The median went from ..." } ]
}
```

Every section holds every row, whether or not the two captures differ in it; `differs` and `change` say
which do.

| Member | Meaning |
|---|---|
| `fail_on`, `failing` | The classes named with `--fail-on`, and whether one of them has a regression. The exit code is 1 exactly when `failing` is true. |
| `baseline`, `candidate` | The two captures. `taken_under` says, in a sentence, the load each was taken under: Which `dsido load` commands were running, the one-minute load average at each end of the run and the processors, all from the capture's `machine_state` records, which a run with `--soak` and `dsido load` write. A capture with none says that the machine's state was not recorded, and is never called idle. `machine` holds the readings: `when`, `record`, `processors`, `load_one_minute`, `memory_available_kb`, `memory_total_kb` and `loads` (each with `kind`, and `workers` or `megabytes`), which is `null` where the capture could not look for loads. |
| `clocks` | `one_machine_one_boot`, `one_machine_two_boots`, `two_machines`, or `not_known` when a capture lacks a machine or boot identifier. `clocks_statement` is the same in a sentence. |
| `environment` | One row per fact, always the same ten. A side that does not record a fact has `null`. |
| `dissectors` | How each dissector fared. A side that does not list it has `null`. `differs` is about the status and not the record count. |
| `advertised` | Two sections, `Wayland globals` and `Portal interfaces`. `baseline_looked` and `candidate_looked` say whether that capture holds a reading of what is advertised: The dissector ran, and for the portal its frontend owned its name, since a portal that is not running is not asked what it exports. When either is false every row's `change` is `not_compared` and the section's `not_compared` gives the reason; it is `null` otherwise. Otherwise `change` is `same`, `only_in_baseline`, `only_in_candidate`, `version_raised`, `version_lowered` or `changed` (advertised a different number of times, or with a version one side could not read). `count` is how many times the interface is advertised. |
| `portal_capabilities` | Every property of the portal's RemoteDesktop, ScreenCast and InputCapture interfaces, as text; a bitmask has the names of its set bits after the number. |
| `health` | One row per function (`route` is `null`) and one per route. `change` is `same`, `better`, `worse`, `lost_coverage` (examined in the baseline only), `gained_coverage` or `changed` (examined in neither, for different reasons). |
| `findings` | `gained` are raised by the candidate and not the baseline, `lost` the other way, `in_both` the identifiers both raise. |
| `timing` | One row per figure either capture has. A figure one capture lacks is `null` there and has no difference. `across` repeats `clocks` on each row. `not_compared` is the reason no difference was taken although both captures have the figure: It is on different clocks in the two, or it is time a person took. `median_difference_ns` is the candidate less the baseline and `median_ratio` the candidate divided by the baseline. `p95_difference_ns` is present only when both counts are 20 or more and `p99_difference_ns` only with 100. |
| `portal_start` | One row for each kind of portal session whose `Start` was timed with a restore token in either capture: That `Start` and the `Start` through the dialog, on each side, so that a baseline taken with the dialog and a candidate taken with a token stand side by side. Empty when neither capture sent a token. `with_token_median_difference_ns` is the candidate less the baseline when both sent a token and neither `Start` is a person's time, and `null` otherwise: No difference is taken between a `Start` a person answered and one the portal answered. |
| `timing_refused` | What each capture's own timing report refused to compute, with `capture` `baseline`, `candidate` or `both`. |
| `timing_policy` | The two numbers the `timing` class of regression was decided by. |
| `regressions` | Every regression found, in all five classes, whatever `--fail-on` named. `class` is `findings`, `health`, `coverage`, `interfaces` or `timing`. |

### `matrix`

```json
{
  "schema_version": "v1",
  "columns": [ { "number": 1, "source": "sway.json", "tool": "dsisee", "tool_version": "0.1.0", "timestamp": "...",
                 "desktop": { "compositor": "Sway", "version_output": "1.11", "...": "..." },
                 "label": "Sway (1.11)", "clock_group": 1 } ],
  "health": [ { "function": "capture", "route": "ext_image_copy_capture", "name": "...", "states": ["working", "absent", "absent"] } ],
  "findings": [ { "id": "CLIP-002", "severity": "info", "title": "...", "raised": [false, true, false] } ],
  "timing": [ { "name": "ext_image_copy.request_to_ready", "clock": "instrument_arrival", "waits_for_person": false,
                "cells": [ { "count": 3, "median_ns": 16222000, "p95_ns": null, "max_ns": 16842000, "clock": "instrument_arrival" }, null, null ] } ],
  "all_timings": false
}
```

`states`, `raised` and `cells` have one entry per column, in the order of `columns`. A `cells` entry is
`null` where the capture has no records for the figure. `p95_ns` is `null` below 20 values. A row's `clock`
is `null` when the captures that have the figure have it on different clocks. `clock_group` is the same
number for columns that name one machine and one boot. `label` is `desktop not recorded` when the capture's
records name none, followed by `(WAYLAND_DISPLAY was not set where the capture was taken)` when that is why. `findings` lists only the findings at least one capture raises. `version_output` of a
`desktop`, here and in `compare`, is what the version command stated: The version member of a JSON answer
(`human_readable` from `swaymsg`, `version` from `hyprctl`), or the line of a text answer that states the
version, whole. It is absent when no command's answer states one this build can read.

### `replay`

```json
{
  "schema_version": "v1",
  "captures": [
    {
      "source": "old-capture.json",
      "written_by_tool": "dsisee",
      "written_by_version": "0.1.0",
      "read_by_version": "0.1.0",
      "schema_version": "v1",
      "written_by": "same",
      "mechanisms": [ { "mechanism_id": "portal", "records": 23, "listed": true, "known_to_this_build": true } ],
      "against_stored": { "member": "health", "state_changes": [], "not_in_stored": [], "findings_gained": [], "findings_lost": [] },
      "health": { "overall": { "...": "..." }, "functions": [], "findings": [] },
      "timing": { "clock": { "...": "..." }, "captures": [], "durations": [], "rates": [], "refused": [] }
    }
  ]
}
```

One entry per capture. `written_by` is `older`, `same`, `newer` or `not_comparable`, from the two version
numbers. `mechanisms` lists each mechanism the capture lists or has records of; `known_to_this_build` is
false for one no lens of this build reads, whose records are passed over. `against_stored` is `null` when
the file has no `health` member; otherwise `state_changes` holds each function or route (`function`,
`route`, `stored`, `now`) the stored reading and this build's give differently, `not_in_stored` what this
build reports and the stored reading lacks, and the two findings lists what is raised now and not stored,
and stored and not raised now. The line under `also_looked_for` is set against the stored one the same way:
A change of it has `function` `also_looked_for` and the line's `id` as `route`, as in `compare`, and a
reading stored by a build from before the line existed names it in `not_in_stored` as
`also_looked_for/<id>`. `health` and `timing` are as under those commands.

`--out <file>` writes the capture with one member added, `replay`: `read_by_version`, `health` and `timing`.
The file is a capture and every command reads it.

### `scrub`

The set goes to the `--out` directory. Standard output gets:

```json
{
  "schema_version": "v1",
  "source": "captures",
  "out": "publishable",
  "manifest": "publishable/MANIFEST.json",
  "manifest_sha256": "9e567a2f...",
  "files": [ { "file": "sway.json", "bytes": 180908, "sha256": "9dd426f3...", "records": 142, "tool": "dsisee", "tool_version": "0.1.0" } ],
  "not_taken": [ { "file": "notes.txt", "reason": "not a .json or .jsonl file" } ],
  "redaction": { "replaced": [], "left_inside_longer_words": 0, "kept": [] }
}
```

`MANIFEST.json` is a document of its own, with `schema_version` first:

| Member | Meaning |
|---|---|
| `made_by`, `made_by_version` | `dsitell` and its version. |
| `digest` | How `sha256` was computed: Over the file's bytes, in hexadecimal. |
| `files` | Each file written: `file` (its name in the directory, after redaction, and with the extension `.json` where the source was a stream named `.jsonl`), `bytes`, `sha256`, `records`, and the `tool` and `tool_version` that took the capture. |
| `files_not_taken` | How many files of the source directory are not part of the set. Their names are not in the manifest. |
| `redaction` | As under `bundle`, counted over the whole set. |

Each file of the set is a capture with three members added: `redaction` (the same counts, for the whole
set), `redaction_covers` (a sentence that says so) and `health`.

### `findings`

```json
{
  "schema_version": "v1",
  "findings": [
    {
      "id": "SES-001",
      "severity": "notice",
      "title": "The session's type is not Wayland",
      "raised_when": "...",
      "explanation": "...",
      "action": "..."
    }
  ]
}
```

The whole catalog, or the one entry asked for. `findings.md` is the same content as a page.

### `loop`

```json
{
  "schema_version": "v1",
  "injection_capture": "inject.json",
  "witness_capture": "witness.json",
  "clock": { "machine_id": "...", "boot_id": "...", "instrument_clock_id": 1 },
  "closed": true,
  "route": "inject-wlr",
  "injection": { "route": "inject-wlr", "action": "text", "typed": "hi", "skipped": "", "...": "..." },
  "steps": 4,
  "paired": 4,
  "not_seen": [],
  "pairs": [
    { "seq": 0, "step": "key", "event": 0, "requested_to_delivered_ns": 412000,
      "sent_to_delivered_ns": 371000, "delivered_to_frame_callback_ns": 9100000,
      "delivered_to_presented_told_ns": 9400000, "delivered_to_presented_ns": null }
  ],
  "requested_to_delivered": { "count": 4, "min_ns": 0, "median_ns": 0, "p95_ns": 0, "p99_ns": 0,
                              "max_ns": 0, "jitter_ns": 0.0, "excluded_two_clock": 0 },
  "sent_to_delivered": null,
  "delivered_to_frame_callback": null,
  "delivered_to_presented_told": null,
  "delivered_to_presented": null,
  "one_clock": null,
  "rests_on": null,
  "not_computed": [ { "name": "loop.delivered_to_presented", "reason": "..." } ],
  "key_focus": { "held": "throughout", "first_key_requested_ns": 5120000000, "last_key_sent_ns": 5161000000,
                 "focused_ns": 41000000, "key_steps_with_focus": 4, "key_steps_without_focus": 0,
                 "first_focus_ns": 2030000000 },
  "witness": { "input_events": 4, "had_keyboard_focus": true, "...": "..." },
  "injection_ended_ns": 5170000000,
  "events_after_injection": 0,
  "presented_left_out": 0
}
```

`injection_capture` and `witness_capture` are the two files. `injection` is the summary of what was injected
(the `summary` of a `dsido` capture, described below) and `witness` the summary of what reached the window
(the `summary` of `input witness`). `closed` is whether every step a window can see was paired, which is
also the exit code. `steps` counts those steps: Every step but `modifiers`. A pair's five lengths are each
`null` when one of its two stamps is missing, for example for an event no commit answered. The five
distributions have the form `dsitell timing` uses and are `null` when no pair has the length. `not_seen`
lists each step with no event (`seq`, `step`, and `window_had_focus`: For a key step, whether the witness
window had the keyboard focus when the step was written, and `null` for a step that is no key).
`delivered_to_presented`, from an event arriving to the time the compositor says the answering frame was
presented, has two clock names at its ends. It is computed, per pair as `delivered_to_presented_ns` and as
a distribution, only when the compositor named for that time the clock id the witness capture's header
gives as `instrument_clock_id` (`wp_presentation`'s `clock_id` event against the header's `clock`). Then
`one_clock` is an object with that `clock_id` and `rests_on` says the check in words. Otherwise the three
are `null` and `not_computed` lists `loop.delivered_to_presented`, with both clock names and the reason
the two were not taken for one clock: The compositor's clock id is not recorded, the header does not
record the instrument's, as a capture of an older build does not, or the two ids differ.
`presented_left_out` counts the pairs whose answering frame's presentation time was not used, since it
is later than the arrival of the `presented` record that carried it, which a time on `CLOCK_MONOTONIC`
cannot be; such a pair has no `delivered_to_presented_ns`, and is not listed in `not_computed`.

`key_focus` is the witness window's keyboard focus over the time the key steps took, from the first being
requested to the last being written, read from the witness's `keyboard_enter` and `keyboard_leave` records.
It is `null` when the injection had no key step. `held` is `throughout`, `partly` or `never`; `focused_ns`
is how long of that time the window had the focus; `first_focus_ns` is when it was first given the focus,
or `null` when it never was. A compositor delivers a key only to the window with the focus, so a key step
in `not_seen` whose `window_had_focus` is false went elsewhere, and says nothing about the route. A focus
with no `keyboard_leave` after it is counted as held until the witness's last record.

An event is paired with a step only when it arrived before the injection capture's window ended,
`injection_ended_ns` on the instrument's clock. A witness often runs across several commands, and a step
whose own event never came would otherwise be paired with the next command's event of its kind.
`events_after_injection` counts the witness's events of the kinds the injection sent that arrived after
that end and were paired with no step. `injection_ended_ns` is absent when the injection capture's window
does not end on the instrument's clock.

The command refuses, with exit code 2, unless both captures have the same `machine_id` and `boot_id`.

The `witness` member of the `loop` document has `seat_has_touch`: Whether the witness window's seat said
it has a touch device, in the last `seat_capabilities` record, or `null` for a witness that recorded none.
It is the seat's last word and not what the seat had while a touch was sent, which is `touch_reach` below.
Beside it are `seat_touch_gained` and `seat_touch_lost`, how often the seat's records turned to naming
touch and away from it, and `wl_touch_bound` and `wl_touch_released`, how often the witness asked for
`wl_touch` and gave it back (its `seat_device` records; both 0 for a witness of a build from before
2026-11-28, which recorded none).

For an injection with a touch step the document has `touch_reach`, absent otherwise:

| Member | Meaning |
|---|---|
| `first_step_requested_ns`, `last_step_sent_ns` | The injection, as far as touch goes: When its first touch step was requested and its last was written, on the instrument's clock. |
| `seat` | `during_the_injection` when a `seat_capabilities` record that names touch was in effect at some time between the two; `never_during_the_injection` when none was; `not_recorded` for a witness with no such record. A record is in effect from its arrival to the next. |
| `capability_from_ns` | The arrival of the record that named touch and was in effect during the injection, or `null`. Later than `first_step_requested_ns` when the seat gained the capability after the first step. |
| `capability_after_ns` | For `never_during_the_injection`, the arrival of the first record that names touch after the last step, or `null`: A device the compositor took up too late. |
| `wl_touch` | `state`: `held`, with `bound_ns`, for a witness that had asked for `wl_touch` before the first step and not given it back; `bound_late`, with `bound_ns` and `after_first_step_ns`, for one that asked only after it; `not_held`; or `not_recorded`, for a witness that records no `seat_device`, with `capability_came_again`, true when the seat's records turned to naming touch more than once up to the last step: Such a witness kept the object of the first time. |
A touch step is in `pairs` and `not_seen` under its own member (`touch_down`, `touch_motion`, `touch_up`).

### `glass`

```json
{
  "schema_version": "v1",
  "marked_capture": "animate.json",
  "injection_capture": null,
  "read_capture": "capture.json",
  "clock": { "machine_id": "...", "boot_id": "...", "instrument_clock_id": 1 },
  "closed": false,
  "form": "animation",
  "capture_route": "wlr-screencopy",
  "emitter": "animation",
  "reads": { "buffers": 14, "decoded": 12, "not_decodable": 1, "not_found": 1, "not_read": 0,
             "not_read_reasons": {}, "flipped": 0, "lowest_confidence": "1.000",
             "memory": "the instrument's own wl_shm pool, read through the file behind it" },
  "frames": { "committed": 15, "presented": 14, "discarded": 1, "no_feedback": 0, "captured": 12,
              "outside_the_capture": 0, "dropped_by_the_route": [7], "presented_and_in_doubt": 1,
              "skipped_not_presented": 1, "skipped_no_feedback": 0, "repeated_buffers": 0,
              "unpaired_buffers": 0, "buffers_before_the_frames": 1,
              "buffers_after_the_frames": 0 },
  "figures": [
    { "name": "glass.presented_to_captured", "clock": "kernel_monotonic",
      "about": "from the time the compositor says a frame was presented to the captured buffer that shows it arriving",
      "one_clock": { "clock_id": 1 },
      "rests_on": "The compositor named clock id 1 for its presentation times (wp_presentation.clock_id) and the instrument stamps with clock id 1, on one machine and boot, so the two stamps are readings of one clock",
      "distribution": { "count": 12, "min_ns": 2200000, "median_ns": 2300000, "p95_ns": 2480000,
                        "p99_ns": 2480000, "max_ns": 2480000, "jitter_ns": 89628.9,
                        "excluded_two_clock": 0 } },
    { "name": "glass.committed_to_captured", "clock": "instrument_arrival",
      "about": "from a frame being committed to the captured buffer that shows it arriving",
      "one_clock": null,
      "rests_on": null,
      "distribution": { "count": 12, "min_ns": 12400000, "median_ns": 12500000, "p95_ns": 12680000,
                        "p99_ns": 12680000, "max_ns": 12680000, "jitter_ns": 89628.9,
                        "excluded_two_clock": 0 } }
  ],
  "not_computed": [],
  "frame_pairs": [
    { "commit": 0, "counter": 0, "read_record": 19, "committed_to_captured_ns": 12400000,
      "committed_to_presented_told_ns": 11000000 }
  ],
  "events": [],
  "steps": 0,
  "steps_seen": 0,
  "injection_route": null
}
```

`marked_capture` is the capture of the window that drew the markers, `read_capture` the capture whose
buffers were read, and `injection_capture` the injection's, `null` when two captures were given. `form` is
`animation` for two captures and `input_to_pixels` for three. `capture_route` is the mechanism the buffers
came through: `ext-image-copy`, `wlr-screencopy` or `portal-screencast`. `emitter` is `animation` or
`witness`.

`reads` is what the capture's pixel reading came to: `buffers` (how many `marker_read` records the route
wrote), the count of each outcome, `not_read_reasons` (each reason with how many buffers it applies to),
`read_paths` (each `read_path` the records name with how many buffers went through it or were refused by
it, as in `"helper mmap, read-only, synced": 472` or `"libgbm map (gbm_bo_map), read-only": 151`; the
member is absent when no record names a path, which is every capture of a Wayland route into shared
memory), `flipped` (buffers read from the bottom up), `lowest_confidence`
(among the buffers decoded, as text with three decimals, or `null`), `memory` (what the first reading
says the pixels were read from), and `rows_held`, absent when no record of the route holds the figures
of capture-format.md's `rows_held`.

`rows_held` sums those figures over the buffers searched with no marker decoded, and says what was read,
not why. `unmarked` is how many such buffers there were, `not_found` and `not_decodable` together, and
`counted` how many of them have the figures. Each buffer counted is in the first of these groups it fits:
`only_zero` (every byte zero), `one_value` (one value in every pixel that is not zero, by its four bytes in
hexadecimal in the order of memory, as in `"00 00 00 ff": 3`), `colors_zero` (several values, and the
three color bytes of every pixel zero), `more_values` (more distinct values than were counted, with
`counted_to`, the count it stopped at), and `few_values` (from two to as many as were counted, with
`most_few`, the most any of them held). `rows_alike` counts the buffers every row of which was the
first, whatever their group, and `not_counted` holds each reason a record gives for figures it could not
count, with how often; it is absent when empty. The text report prints one line of it, as in `What the
rows held, as read, of 121 of 121 buffer(s) with no marker decoded: 121 held only zero bytes; 121 had
every row byte for byte the same as the first.`, and so does the text of `dsisee capture probe` and
`capture observe`.

`frames` accounts for the frames the window committed with a marker. `presented`, `discarded` and
`no_feedback` are what the compositor said of them and add up to `committed`. `captured` is the frames a
buffer showed. A frame no buffer showed is in exactly one of five: `outside_the_capture` (committed before
the first frame the capture showed, or after the last); `dropped_by_the_route` (its counter is listed: The
compositor said it presented it and no buffer showed it); `presented_and_in_doubt` (presented, and a buffer
that arrived between those of the frames on either side was searched and not decoded, so it may have shown
the frame); `skipped_not_presented`; and `skipped_no_feedback`. `repeated_buffers` counts buffers that
showed a frame an earlier buffer had shown, and `unpaired_buffers` buffers decoded that showed no frame of
this window's capture. `buffers_before_the_frames` and `buffers_after_the_frames` count the buffers that
arrived before the first marked frame was committed, and after the last was, and that showed a frame again
or were not decoded: The window was not presenting then, as when a capture outlasts an animation and
records the still screen, and they are not in `repeated_buffers`. `nothing_paired_because` is present only
when `captured` is 0: A list of sentences that name the first thing pairing needs that no buffer met (none
decoded, with the count of each outcome; markers of the other emitter; counters the window did not commit,
with both ranges; no record of a buffer's arrival; or every arrival before its frame's commit), and what
the capture's source was, the window with its app id and title or the output.

`session` is present when one of the captures holds a watch of its own session: `from_capture`, the file
whose watch it is (the reading capture's, or the marked one's where the reading one has none); `seen`,
what the watch says, in the form given under `timing --series`; `buffers_while_away`, the buffers a marker
was looked for in while the session was locked, idle, not active or had an output switched off, with
`decoded_while_away` and `unmarked_while_away` of them; and `frames_committed_while_away`, the marked
frames the window committed in such a span.

`figures` lists each figure that has at least one length, in the order of the path, with the clock its
start stamp is on and its distribution in the form `dsitell timing` uses. The names: `glass.requested_to_delivered`,
`glass.delivered_to_committed`, `glass.committed_to_presented`, `glass.committed_to_presented_told`,
`glass.presented_to_captured`, `glass.committed_to_captured` and `glass.requested_to_captured`; the
animation form has the third to the sixth. No figure is a sum of others.

`glass.committed_to_presented` and `glass.presented_to_captured` have the time the compositor says the
frame was presented at one end and a stamp of the instrument's at the other, which are two clock names.
They are computed in one case: The compositor named, with `wp_presentation`'s `clock_id` event, the clock
id that the header of each capture involved gives as `instrument_clock_id`, and, for the second, the two
captures name one machine and one boot. Such a figure has `one_clock`, an object with the `clock_id` the
check was made on, and `rests_on`, the check in words; both are `null` for every other figure. In every
other case the two are in `not_computed`, each with both clock names and the reason the two were not taken
for one clock: The compositor's clock id is not recorded, a header does not record the instrument's, as a
capture of an older build does not, the ids differ, or the captures are of two machines or boots.
A frame whose presentation time is later than the arrival of its `presented` record, which a time on
`CLOCK_MONOTONIC` cannot be, gives neither figure a length: The figure then has `left_out` (`count` and
`reason`), absent when none was left out, and a figure every frame of which was left out is in
`not_computed` with the same words.

`frame_pairs` is the animation form's pairs, one for each captured frame: `commit`, `counter`,
`read_record` (the index of the `marker_read` record in the read capture), and two lengths, each `null`
when a stamp is missing. `events` is the input form's: One for each step the witness saw, with `seq`,
`step`, `event`, `commit` and `counter` (`null` when the event was answered by no frame with a marker),
`captured`, and `requested_to_delivered_ns`, `delivered_to_committed_ns`,
`committed_to_presented_told_ns`, `committed_to_captured_ns` and `requested_to_captured_ns`, each `null`
when it was not measured. `steps` and `steps_seen` are the steps a window can see and those the witness
saw, and `injection_route` the injector's mechanism.

`closed` is also the exit code: In the animation form, at least one frame was captured and none that was
presented was dropped or is in doubt; in the input form, every step was seen and the frame that answers it
was captured. The command refuses, with exit code 2, unless every capture has the same `machine_id` and
`boot_id`.

### `clipboard`

```json
{
  "schema_version": "v1",
  "set_capture": "set.json",
  "watch_capture": "watch.json",
  "clock": { "machine_id": "...", "boot_id": "...", "instrument_clock_id": 1 },
  "closed": true,
  "set": { "route": "set-wlr-data-control", "selection": "selection", "bytes": 33,
           "sha256": "...", "set": true, "sends": 1, "sends_failed": 0, "cancelled": false,
           "released": "hold_elapsed", "send_asked_to_written": { "count": 1, "...": "..." } },
  "watch": { "routes": ["ext-data-control"], "selections": [], "reads": [], "...": "..." },
  "read_back": [
    { "read_record": 94, "mime_type": "text/plain;charset=utf-8", "bytes": 33,
      "selection_initial": false,
      "set_to_seen": { "start": {}, "end": {}, "spans_two_clocks": false, "uncertainty_ns": null },
      "seen_to_received": {}, "set_to_received": {}, "read_requested_to_send_asked": {} }
  ],
  "different_content": [],
  "found_already_set": 0,
  "set_to_seen": { "count": 1, "min_ns": 0, "median_ns": 0, "p95_ns": 0, "p99_ns": 0, "max_ns": 0,
                   "jitter_ns": 0.0, "excluded_two_clock": 0 },
  "seen_to_received": null,
  "set_to_received": null,
  "read_requested_to_send_asked": null
}
```

`set` is the summary of the driver's capture and `watch` of the watcher's, as `dsido clipboard set` and
`dsisee clipboard observe` print them. `read_back` lists each read of the same selection that ended after
the set, was whole, and has the driver's `sha256`; each of its four durations is `null` when one of its
two stamps is missing. `different_content` holds the record indexes of the reads after the set that are
not whole or have another fingerprint. The four distributions are over `read_back` and are `null` when it
has none. A read whose selection the watcher found already there when it bound (the watcher's selection
record has `initial` true) has `selection_initial` true and `null` for `set_to_seen` and `set_to_received`:
The watcher did not see the selection being set, and the time it was told of it is the time it connected,
so a length from the set to there would measure how much later the watcher was started. `found_already_set`
counts those reads. Their `seen_to_received` and `read_requested_to_send_asked` stand, as do the watcher's
own read figures in `watch`, which are measured inside the watch. Each entry of `watch.selections` has
`initial` too. `closed` is whether the content came back at least once, which is also the exit code. No member
holds content: Neither capture does.

The command refuses, with exit code 2, unless both captures have the same `machine_id` and `boot_id`.

### `audio`

```json
{
  "schema_version": "v1",
  "play_capture": "play.json",
  "stream_capture": "stream.json",
  "clock": { "machine_id": "...", "boot_id": "...", "instrument_clock_id": 1 },
  "closed": true,
  "play": {
    "stream": { "connect_record": 1, "node_asked": null,
                "peers": [ { "record": 6, "node": 48, "name": "alsa_output...", "media_class": "Audio/Sink" } ],
                "offered": [ { "sample_format": 283, "sample_format_name": "F32_LE", "rate": 48000, "channels": 1 } ],
                "chosen": { "sample_format": 283, "sample_format_name": "F32_LE", "rate": 48000, "channels": 1 },
                "chosen_record": 4, "sink_formats": 1, "states": ["connecting", "paused", "streaming"],
                "error": null, "closed": null, "buffers": 33, "frames": 33792, "buffer_records": [8, 43],
                "reported_delay": { "count": 33, "median_ns": 53333333, "...": "..." },
                "delays_not_counted": 0 },
    "action_record": 0, "marker": "mls-11x2", "level_dbfs": -40.0, "repeat": 3, "interval_frames": 9600,
    "played": [ { "record": 14, "index": 0, "first_frame": 5120, "requested_ns": 5100235587158,
                  "written_ns": 5100235625158, "reported_delay_ns": 53333333 } ]
  },
  "listen": {
    "stream": { "...": "as under play" },
    "detector_record": 55, "listening": true, "not_listening": null, "expected": 3,
    "heard": [ { "record": 56, "first_frame": 12288, "score": 0.99991, "marker_start_ns": 5100256435024,
                 "uncertainty_ns": 21333333, "reported_delay_ns": 21333333 } ]
  },
  "pairs": [
    { "index": 0, "played_record": 14, "heard_record": 56, "score": 0.99991,
      "played_to_heard": { "start": { "clock": "instrument_arrival", "value_ns": 5100235625158, "role": "marker_buffer_written" },
                           "end": { "clock": "instrument_arrival", "value_ns": 5100256435024, "role": "marker_start" },
                           "spans_two_clocks": false, "uncertainty_ns": 21333333 },
      "play_reported_delay_ns": 53333333, "monitor_reported_delay_ns": 21333333 }
  ],
  "unpaired_heard": [],
  "same_node": true,
  "played_to_heard": { "count": 3, "min_ns": 20792446, "median_ns": 20809866, "p95_ns": 20848066,
                       "p99_ns": 20848066, "max_ns": 20848066, "jitter_ns": 23229.0, "excluded_two_clock": 0 },
  "played_to_heard_uncertainty_ns": 21333333,
  "play_reported_delay": { "count": 3, "median_ns": 53333333, "...": "..." },
  "monitor_reported_delay": { "count": 3, "median_ns": 21333333, "...": "..." }
}
```

`play` is the summary of the driver's capture and `listen` of the watcher's, as `dsido audio play` and
`dsisee audio stream` print them. `pairs` has one entry for each marker the driver played, in order.
`heard_record`, `score` and `played_to_heard` are `null` for a marker that was not heard. A marker heard
answers a marker played when its `marker_start_ns` is at or after the played marker's `written_ns` and
before the next one's; `unpaired_heard` holds the record indexes of the markers heard that answer none.

Three kinds of figure are kept apart:

- `played_to_heard`, of a pair and as the distribution over the pairs, is measured: Both of its stamps are
  on `instrument_arrival`. Its end is the watcher's `marker_start`, which was worked out from a buffer's
  arrival, so each duration carries `uncertainty_ns`, one buffer period of the monitor stream, and
  `played_to_heard_uncertainty_ns` is the largest among the pairs.
- `play_reported_delay_ns`, `monitor_reported_delay_ns`, the two distributions of them and each stream's
  `reported_delay` are what PipeWire reported in a stream's time report (`pw_time.delay`), converted from
  ticks at the rate the same report gave. They are PipeWire's figures. Nothing adds one to a measured time
  or takes one from it. A report that was not read, or whose delay is below zero, is not counted, and
  `delays_not_counted` says how many.
- No member holds a duration between a time PipeWire gave and a time the instrument read. `dsitell timing`
  lists that pair under `refused`.

`same_node` is whether both streams were linked to one node, and `null` when either capture holds no
`link` record. `closed` is whether every marker played was heard, which is also the exit code. No member
holds a sample: Neither capture does.

The command refuses, with exit code 2, unless both captures have the same `machine_id` and `boot_id`.

## dsido

Every `dsido` command prints a capture, as `dsisee` does, with `tool` `dsido`: The header, the environment,
the outcome of the injector or dissector it ran, and the records. `capture-format.md` describes them.

`clipboard set` adds a `summary` with `route` (`route`, `chosen_because`) and the members of `set` under
`dsitell clipboard` above. `audio play` adds one with `play`, the `play` member of `dsitell audio` above,
and `audio`, the audio function of the health summary of the capture; in a build without the `pipewire`
feature it prints no capture and ends with the error object, whose `kind` is `not_available`. `output set` adds one with `route` (`interface`, `mechanism_id`, `chosen_because`: Which of the three
interfaces the change went through and why), `driver`, `not_tested_because` (set on KWin, whose protocol
has no test), `output`, `asked`, `test_only`, `configurations` (each with `record`, `purpose`, `answer`
in the interface's own word, `said`, which is what the desktop said with a refusal, and
`requested_to_answered`), `restored`, `before` and `after`.

The three `inject` commands and the three `replay` commands add a `summary`:

| Member | Meaning |
|---|---|
| `route` | The injector's `mechanism_id`: `inject-eis`, `inject-wlr` or `inject-kernel`. `null` when the injector fell short and wrote no record. |
| `action` | The word of the vocabulary that was asked for. |
| `typed`, `skipped` | For `text`: The characters whose key was sent, and those with no key in the US layout table. |
| `steps_planned`, `steps_sent`, `steps_by_member` | How many steps the action is, how many were sent, and the count of each kind. |
| `keymap` | Whose keymap decides what the keys produce, in the route's own words. |
| `request_to_sent` | From each step being requested to its having been written, as a distribution. |
| `layout`, `refused` | `layout` is present when a text was typed on a layout named with `--layout`. `refused` is present when characters were refused: Each once, with `character`, `code_point` and `reason`. |
| `witness_wait` | Present when the command waited for a witness window (`--wait-witness`): `focused`, `waited_ns` and `limit_ms`. The wait ended before the first step was requested and is in no figure of a step. |
| `device` | Present for a capture of the kernel route whose `device_destroyed` holds the device's times: `created_to_first_event_ns`, from the device being there to its first frame of events, which is how long a reader had to find it; `last_event_to_destroy_requested_ns`, from its last frame to its being let go, which is how long a reader had to take what was written; and `frames_written`. Each is `null` where a stamp it needs is not in the capture. |
| `before_first_step` | Present when the capture holds a `settle` or a `touch_wait` record: What came between the route's device being there and its first step. `settle_ms` and `settled_ns`, what the settle was asked for and how long it took; `touch_wait_limit_ms`, `touch_waited_ns` and `touch`, the wait for a witness's note to say its seat has touch and it holds a `wl_touch`, and whether one did. Each ended before the first step was requested and is in no figure of a step. |
| `touch_placing` | Present for a capture of the libei route whose touch steps hold `in_region`: `in_a_region` and `in_no_region`, how many touch positions were sent inside a region of the device and how many inside none, which the protocol has discarded, and `placed`, how a position was laid over the regions, in the route's words. |
| `dialog_wait_ns` | How long the permission dialog took, on a route that shows one. |
| `portal_started_by_this_command` | Whether the portal was not running and the command had D-Bus start it. `null` on a route that calls no portal. |
| `replay_of` | For a `replay` command: A sentence naming the route the replayed capture came through, the version that wrote it and when it was closed. `null` for an `inject`. |

The three `replay` commands print the same document as the route's `inject`.

`screen animate` adds a `summary` of what was presented: `rate_hz` and `pattern` as asked for, `commits`,
`marked_commits`, `presented` and `discarded` (what the compositor's feedback said), `ticks_missed` and
`ticks_missed_by_reason` (ticks of the schedule that got no frame), `deadline_to_commit` and
`presented_interval` as distributions (the first on the instrument's clock, the second on the
compositor's), `presentation_clock_id`, `refresh_ns`, `presented_late` (frames presented more than one and
a half refresh periods after the one before, or `null` when the feedback named no refresh period),
`presented_left_out` (presented times left out of the two before it, since they are later than the
arrival of their record, which a time on the clock the compositor named cannot be) and `ended`.

`load cpu` and `load memory` add a `summary` of the load: `kind` (`cpu` or `memory`), `workers` or
`megabytes`, `how` it ended, `ran_ns`, `instrument_cpu_ns` (the processor time the instrument's own process
used for it) and, for `cpu`, `steps`.

`input-capture enable` adds no summary. When an injector falls short the capture is still the document on
standard output, with the injector's outcome in `dissectors`, and no error object follows it; the reason is
on standard error and the exit code is 1.
