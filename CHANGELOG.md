# Changelog

All notable changes to lamco-dsi-tools are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). A version names the toolkit: The programs
`dsisee`, `dsido`, `dsitell` and `dsido-uinput` are released together. The helper crate
`lamco-dmabuf-read` (`dsi-dmabuf-read` before 0.4.2) has a version of its own, which moves only when the
crate changes, so the two need not stay equal.

## [Unreleased]

## [0.6.1] - 2026-12-28

This release has one fix, a dependency's. The helper crate `lamco-dmabuf-read` is not changed and stays at
0.4.3.

### Fixed

- **A message with an unknown header field no longer cuts a program off from the bus**
  (RUSTSEC-2026-0724). zbus stopped reading its connection for good at such a message. On a dbus-broker 37
  session bus, one signal from another program ended a running `dsisee portal probe --soak` early, and the
  report still said it had run its length. zbus is now 6.9.0, which reads past such a field.

## [0.6.0] - 2026-12-16

A capture file is now created readable by its owner only, which changes a default on purpose. `--out` on
`dsisee` and `dsido`, the stream file of a `--soak` run and `dsitell replay --out` made their files with the
process's umask before, so on most accounts every user of the machine could read them. They are created with
mode 0600 now. `dsitell bundle` and `dsitell scrub` write copies made to be passed on, and keep the ordinary
mode. The screen cast's portal route gains ways to reproduce what a sender does with its consumer's
buffers and formats (`--hold-buffers` with `--hold-for`, and `--pixel-formats`), and `capture observe` gains
the compositor's cost for each captured frame (`--quiet-reference`). `dsitell timing` computes a frame's age
where the compositor's clock is the instrument's, and `dsitell health` and `dsitell timing` say how a stream
was negotiated. `dsitell health` also has a new state for a route the instrument tried and could not carry
through. Where a feature has not been run against a compositor or a sender, its entry says so. The helper crate
`lamco-dmabuf-read` is not changed and stays at 0.4.3.

### Added

- **A consumer that holds buffers and gives them back late: `--hold-buffers <N|all>` and `--hold-for
  <duration>`** on `dsisee capture probe` and `capture observe`, portal route. A sender that takes each
  buffer back as it returns can stop sending once its consumer has held all of them (PipeWire 1.6 did), and
  `dsisee` could not be that consumer. With the flags it keeps the first N buffers its sender gives, or
  every one, for the time given from the first (default 2s) and then gives them all back. Each held buffer
  is recorded as any other, and the release is a `buffers_released` record: How many, for how long, how long
  nothing arrived to be held before the release, how many came meanwhile and went back at once, and whether
  the time was up or the read ended. `dsitell health` and `dsitell timing` say it (`held` in the streams
  of the timing JSON). The read lasts until the buffers are given back. **Hold mode leaks one PipeWire
  stream object per run, and no other mode does**: The crate forbids unsafe code, and the library's buffer
  guard gives its buffer back when it is dropped, so a buffer can be kept past the event that dequeued it
  only by keeping the stream it borrows for good. The stream is disconnected when the read ends, the process
  ends with the command, and the helper crate is not changed. The flags are refused with `--soak` and on a
  Wayland capture protocol. Tested against a fake producer on a running PipeWire daemon, which the test
  skips, and says so, where there is none; not run against a compositor.
- **The pixel formats the consumer accepts, and the one it prefers: `--pixel-formats <LIST>`** on `dsisee
  capture probe` and `capture observe`, portal route. A sender that gives a consumer its preferred format
  when both are on offer (PipeWire 1.6 does) behaves otherwise for a consumer that names BGRx first and
  one that names RGBx first, and the instrument offered its four formats in one fixed order, so a sender's
  format negotiation could not be tried. The list names formats from the eight 8-bit RGB ones by SPA's
  names (`RGBx,BGRx`), each is offered as a DMA-BUF format and again as a memory format in that order, and
  `--modifiers all` offers back what the node lists for those formats only. The default is the order
  before the option, so a command line without it makes the offer it made, byte for byte. It is refused on
  a Wayland capture protocol, which has no negotiation. Not run against a sender here.
- **The compositor's cost per captured frame: `dsisee capture observe --quiet-reference <seconds>`.** The
  compositor's processor time over a capture was shown as ticks between two readings, and the frame count,
  the same time with nobody capturing and the figure for each frame were worked out by hand from `/proc`.
  With the flag the command first holds still for that many seconds with nothing capturing and reads the
  machine's state at both ends of the wait (`machine_state` with `when` `reference_start` and
  `reference_end`), then runs the capture as before. The text report, the JSON `summary` (`compositor_cost`)
  and `dsitell timing` (`per_frame` under the capture's processor time) give the frames delivered, the
  process's ticks in the run and in the quiet window, and the milliseconds for each frame: Net of what the
  compositor spends unasked over the run's time, and gross beside it. A figure whose two windows are of two
  processes, or whose run delivered no frame, is not given, with why. The two reference readings are left
  out of the run's own figures, and the flag is refused with `--soak`.
- **A screen cast frame's age, on one machine.** `dsitell timing` listed `portal_screencast.pts_to_arrival`
  as not computed, since the buffer's `pts` is on the compositor's clock and the arrival on the
  instrument's. The portal route of `dsisee capture observe` and `capture probe` now asks the compositor of
  the display it runs under which clock it names for its presentation times (`wp_presentation`'s
  `clock_id`) and records it as a `presentation_clock` record of the portal-screencast dissector, or why it
  could not (no display, no `wp_presentation`). Where that is the clock the instrument stamps with
  (`CLOCK_MONOTONIC`), `timing` computes the age of each frame, on the same check `dsitell glass` uses for
  the compositor's presentation times: A `pts` later than its buffer's arrival is left out and counted. The
  `pts` itself names no clock, so it is read as on the compositor's presentation clock, which the report
  says. A capture that names another clock, none, or was taken before this build has the figure under "Not
  computed" with why, as before. Not run against a compositor here.
- **The negotiated format and the buffers as flat fields on the portal route.** Which modifier a DMA-BUF
  run got meant reading typed trees in the records, or the producer's own log. The `summary` of `dsisee
  capture observe` and of `capture probe` on the portal route now has `negotiation`: `spa_format`, the
  derived `drm_fourcc` and `drm_format`, the `modifier` in hexadecimal and its name where DRM's table has
  one, `buffer_kind`, every type seen in `data_types`, `data_blocks_per_buffer` and `planes`. The text
  report prints a `Negotiated:` line and a `Buffer data:` line. Read from the records of a capture, so a
  stored one has them too.
- **The layout of a stream's buffers on the portal route: data blocks, planes, chunk strides and
  offsets.** A run of two-plane buffers showed only `DmaBuf 1000` for 500 frames, which a reader had to
  divide to see two planes. `negotiation.layouts` in the JSON `summary` lists each way the data blocks of a
  buffer were laid out and how many buffers had it, each block with its type, chunk offset and chunk
  stride, and the text report prints a `Buffer layout` line for each of the first four.
- **`dsitell health` and `dsitell timing` say how a screen cast's stream was negotiated.** Neither printed a
  format, a buffer type or count, a state change or a renegotiation, though the capture records them, in a
  nested encoding that took a script to read. The portal route of `health` now has statements for the
  negotiated format and modifier, the kind of the buffers with their data blocks, planes, strides and
  offsets, each `Format` the stream was handed with how many times it changed the pixel format or the size,
  and the states it entered, each on the records it rests on. `timing` ends with a `Stream of` part with the
  same, and its JSON has `streams`. `dsisee capture observe` prints the `Formats the stream was handed`
  line. Read from stored records, so an old capture has them too.

### Changed

- **`--modifiers all` on a node that lists no modifier says so, and reads the node once more.** A producer
  may publish its DMA-BUF formats a few milliseconds after it creates the node, and a run that asked for
  every modifier the node lists then fell back to memory buffers with exit 0, looking like a run that
  asked for memory. The node's formats are now read a second time, 100 ms after an answer that listed no
  modifier, before the stream is connected, and the `stream_connect` record's `note` says which reading
  the offer rests on. The text report prints `Modifiers the node lists: none` and that `--modifiers all`
  found no modifier on the node, and `dsitell health` says the same on the portal route. The two note
  texts no longer hold runs of spaces. Not run against a producer here: The second reading is tested by
  its decisions, with no PipeWire node.
- **`dsitell health` reads the portal from a portal session's own records.** A capture of `capture
  observe --route portal` (or `eis probe`, `eis observe`, `dsido eis inject`, `input capture`) records
  the whole session, each call to the portal with its time and the interface's version, and lists no
  `portal` dissector, so the Portal section said the capture lists none and read as if the portal had
  not been looked at. The section now lists what the session's records show: The calls the frontend
  answered, with the time each took, and the version of the interface. It is `working` unless the
  session ended in a fault, and says the exported interfaces were not read. A capture with a `portal`
  dissector is read as before.
- **`dsitell health` says a route was tried and failed.** A route of ext-image-copy-capture-v1 whose
  buffer the instrument could not make on its own side (`--buffers dmabuf` on a machine with no render
  node, or where libgbm allocates nothing) was labeled `not examined`, with the failure only in the
  statement under it. It is now `tried and failed` (`tried_failed` in JSON), with the same statement.
  It is not a claim about the desktop: No finding rests on it, the exit code is 0 and a JUnit case is
  skipped, as for `not examined`. It counts in `overall.state` beside `absent`, and a function whose
  routes are all in that state or not examined takes it. A summary of an earlier build gave
  `not_examined` for such a route. A route whose buffer the compositor refused is still `broken`.

### Security

- **A capture file is created readable by its owner only.** `--out` on `dsisee` and `dsido`, the stream
  file a run with `--soak` writes, and `dsitell replay --out` created their files with the process's
  umask, which is 022 on most accounts, so a recording of what a machine said (names, identifiers, paths,
  and what was asked for) could be read by every user of the machine. The file is now created with mode
  0600. The mode is given when the file is created, so the umask can only take bits from it, and a file
  that exists already keeps the mode it has, since that mode applies on creation only. `dsitell bundle`
  and `dsitell scrub` write redacted copies made to be attached to a report, and keep the ordinary mode on
  purpose. A capture file written by an earlier build keeps the mode it was created with, which
  `chmod 600` changes. `CaptureSink` has a `shareable` field, false by default, for the one caller of
  another toolkit that writes a redacted copy through it.

## [0.5.0] - 2026-12-10

Capture into graphics buffers, what the compositor spends, and timing that refuses what it cannot vouch
for. `--buffers dmabuf` has the instrument copy frames of ext-image-copy-capture-v1 into DMA-BUFs it
allocates through libgbm, the way a remote desktop or screen recording client does, since a compositor
may treat such a client otherwise than one that copies into shared memory. Every capture over a window
now records the processor time of the compositor's own process, found as the holder of the Wayland
socket and never by a name, and the machine's steal. A presentation time that cannot be on the clock it
names is left out of every figure and reported, and the instrument no longer declares its buffer damaged
on every frame, which had made one compositor report full damage. Three dependencies move past published
advisories. The README's table says what of this has been run, and where.

### Added

- **DMA-BUF client buffers on ext-image-copy-capture-v1: `--buffers <shm|dmabuf>`** on `dsisee capture
  probe` and `dsisee capture observe`, default `shm`. A compositor may treat a client that copies into a
  graphics buffer otherwise than one that copies into shared memory (cosmic-comp damages the whole frame
  each time for the one and only what changed for the other), and the instrument made shared memory
  only, so no capture could show it. With `dmabuf` the buffer is allocated through libgbm on the render
  node whose device number the session's `dmabuf_device` names, found by `stat` on the nodes under
  `/dev/dri`, in the format the shared-memory buffer would have where the session offers it as a DMA-BUF
  too, with exactly the modifiers it offered, and handed over through `zwp_linux_dmabuf_v1` with
  `create_immed`. Its `create_buffer` record has `buffer_kind` `dmabuf`, the device and its numbers, the
  render node and how it was found, `drm_format` (fourcc and code), why the format was chosen, the
  modifiers offered, the `modifier` libgbm chose as a number described by vendor byte and value, each
  plane's offset and stride, libgbm's backend and the bound version. A buffer that is not made is a
  `buffer_not_made` record with its step and fault, and the command ends by the fault's kind; it never
  falls back to shared memory. With `--read-markers` it is read through libgbm's own read-only mapping
  (`gbm_bo_map`, through the `gbm` crate's safe `map`), whatever modifier libgbm chose, since the mapping
  gives linear rows of any buffer libgbm made; `--no-dmabuf-map` turns that off. Each `marker_read` names
  the path (`read_path` `libgbm map (gbm_bo_map), read-only`) and the stride the mapping gave
  (`map_stride`, new), and a mapping libgbm refused is `not_read` with libgbm's words and the path, which
  raises `CAP-012` and decides nothing. The cursor's session takes the same kind and hashes its image
  through the same mapping. wlr-screencopy stays on shared memory. The option is in
  every build; a build without the new `dmabuf` feature ends a command asked for `dmabuf` as not
  available, naming the feature. An earlier form of the reading, through the helper crate and only for
  a linear buffer, read no marker in any of 151 buffers on labwc 0.20.3 with virgl on 2026-12-04, where
  shared memory decoded 121 of 121. The reading through libgbm's mapping found none either, on labwc
  0.20.3 and cosmic-comp 1.0.0 with virgl, and on 2026-12-05 the rows it read held only zero bytes: On
  virgl what the compositor writes does not reach the rows the guest maps. Whether a marker is read from
  a DMA-BUF on a graphics driver of real hardware has not been run.
- **The `dmabuf` cargo feature**, which brings in `gbm` 0.18 without its default features and links
  libgbm. It turns on `capture`, and is in `full` and not in `portable`. It does not bring in the helper
  crate, whose one caller is the screen cast's stream reader (`pipewire`). The lock file gains `gbm`
  0.18.0, `gbm-sys` 0.4.0 and `drm-fourcc` 2.2.0.
- **A DMA-BUF where only the implicit modifier is offered:** `--buffers dmabuf` asks libgbm for the
  buffer with no modifier when the compositor offers the implicit one (`INVALID`) and no other, as
  cosmic-comp does on a virtio-gl display. Mesa refuses a list of modifiers that holds that one alone, so
  every allocation there would have failed. `create_buffer` says which way the buffer was asked for
  (`allocated_with`).
- **A DMA-BUF in a format offered only as one:** Where a session offers no format both in shared memory
  and as a DMA-BUF, as labwc 0.20.3 does on a display with no 3D (Xbgr8888 in shared memory, XR24 and
  AR24 as DMA-BUFs), `--buffers dmabuf` takes the first format offered as a DMA-BUF of the four 8-bit RGB
  formats the marker reader knows, where it refused before. `format_chosen_because` says so, and that the
  channels are then in another order than those of a shared-memory capture.
- **The finding `CAP-014`**: The compositor refused a DMA-BUF made to its own constraints. It marks the
  ext-image-copy route broken. A buffer the instrument could not make on its side (no render node, no
  format offered both ways, libgbm refused) is said on the route and decides nothing of its state.
- **A capture says which kind of buffer a Wayland capture route used.** On ext-image-copy-capture and
  wlr-screencopy the instrument makes the buffer a frame is copied into, and the capture did not say
  what it was. The record of each buffer (`create_buffer`) now has `buffer_kind` (`shm`, the only kind
  this build makes) and `size` beside the format, width, height and stride it had, and each request a
  buffer is attached with (`capture`, `cursor.capture`, `copy`, `copy_with_damage`) has `buffer_kind`.
  `dsitell health` names the kind on the route, resting on the buffer's record, and says nothing of it
  for a capture that does not hold the member. The frame timing's `buffer` has `kind` under the same
  rule. The format's version is unchanged: The members are optional, and captures of earlier releases
  read as before.

- **What the machine and the compositor spent while a capture ran is in the capture.** The
  `machine_state` record gains `clock_ticks_per_second`, `cpu_ticks` (the first line of `/proc/stat`,
  with `steal`) and `compositor_process` (the processor time in user and in system mode of the
  compositor's process, from `/proc/<pid>/stat`, with its number, name and start time). They are counters
  in the kernel's clock ticks; nothing is subtracted or converted in a capture. What could not be read is
  recorded as not read, with the reason.
- **Every command that records for a window writes `machine_state`** at its start and at its end. Only a
  run with `--soak` and `dsido load` did. `--machine-every <duration>`, on `dsisee` and `dsido`, adds a
  reading at that interval (`when` is then `interval`).
- **The compositor's process is the one that holds the server end of the instrument's own Wayland
  connection,** and is never looked up by a name. The process `SO_PEERCRED` names is the one that made
  the socket, which on KDE Plasma 6.8 was `kwin_wayland_wrapper`, with 0 ticks over a 10 second run while
  `kwin_wayland` did the work. The instrument now waits for the compositor to answer on a connection of
  its own, asks the kernel's socket diagnostics (`NETLINK_SOCK_DIAG`, `UDIAG_SHOW_PEER`) for the inode of
  the other end, and looks for the processes whose `/proc/<pid>/fd` hold it. The one holder is taken; of
  two, the child of the socket's creator is taken; any other set takes none. `machine_state` gains
  `socket_creator` (the process `SO_PEERCRED` names, with its number, user and name) and
  `connection_peer` (the two inodes, every holder with its parent and name, how many processes were
  looked in and how many could not be read, and which was taken and why), and `compositor_process` gains
  `found_by` (`connection_peer` or `socket_creator`) and, where the creator was taken,
  `why_not_connection_peer`. The kernel loads its `unix_diag` module on such a request, and the
  instrument loads no module, so the request is sent only where `unix_diag` is already loaded or built
  in; elsewhere the process is the socket's creator and the record says why. `dsitell timing` names the
  process by how it was found, and names the socket's creator where it is another process. Every new
  member is optional, and captures of earlier builds read as before. The search uses `rustix`'s
  `net` feature, which the manifest already asks for, and adds no crate. It has not been run on a
  desktop.
- **Where the kernel's `unix_diag` is not loaded, the compositor's process is the holder of the listening
  Wayland socket.** On KDE Plasma 6.8 (kernel 7.0.0-44-generic) `unix_diag` was not loaded, so the
  lookup above stood down and the record named `kwin_wayland_wrapper` with 0 ticks; Debian's kernel
  builds it as a module, so this is the common case. A second lookup, which loads nothing, now comes
  between the two: The line of `/proc/net/unix` whose name is the display's path, whose flags include
  `__SO_ACCEPTCON` and whose state is `SS_UNCONNECTED` gives the listening socket's inode, and the same
  search of `/proc/<pid>/fd` and the same rule take a holder. Of the wrapper, which keeps the socket, and
  `kwin_wayland`, its child, the child is taken. No such line, or more than one, takes none.
  `machine_state` gains `listening_socket` (the path, how many lines were read and named the path, the
  listening inodes, every holder, the counts, and which was taken and why), and `compositor_process`
  gains `found_by` `listening_holder` and, where the creator was taken, `why_not_listening_holder`.
  `dsitell timing` names a process found this way. Every new member is optional. On KDE Plasma 6.8 on
  2026-12-05 it found the one listening line, held by `kwin_wayland_wrapper` and its child
  `kwin_wayland`, and took `kwin_wayland`.
- **`dsitell timing` gives what was spent** between the first and the last reading of each capture that
  holds the counters: The ticks of the compositor's process, the seconds and the share of one
  processor they come to, and how many of the machine's ticks were steal, each with the two records it
  rests on (`machine` in JSON). The report a run with `--soak` prints has the same lines. It is a
  reading: There is no threshold and no finding.

- **What the rows of a buffer with no marker held, as figures from which no image can be rebuilt.** With
  `--read-markers`, a `marker_read` whose outcome is `not_found` or `not_decodable` now has a member
  `rows_held`: The rows and pixels searched, how many pixels were zero in all four bytes and in the three
  color bytes, the one value every pixel had where they all had one, how many distinct values there were
  up to 256 (`distinct_values`, or `distinct_values_more_than` past it), the smallest and largest byte in
  each of the four places of a pixel, and how many rows were the first row again. They are counted on
  every route that reads markers, in the pass over the bytes the search already had, before the reading's
  end stamp. On 2026-12-04, on virtio-gpu with virgl, no marker was found in any DMA-BUF on labwc 0.20.3
  or cosmic-comp 1.0.0, through either mapping, and what the rows held was not known, since nothing of
  them was kept. On 2026-12-05 these figures said it on cosmic-comp: Every one of 4,136 buffers held only
  zero bytes. `dsitell glass` and the text of `capture probe` and `capture observe` add one line that
  sums the figures, as in "8 held only zero bytes", and the JSON report has them under `reads.rows_held`.
  No finding rests on them. `SECURITY.md` and `docs/reference/capture-format.md` say why none of them can
  rebuild an image: None belongs to a place in the buffer, none is a value of a row, and none says how
  often a value other than zero stood there.
- **The finding `CAP-015`**: The compositor sent presentation times that cannot be on the clock it names.
  It is raised with the count and the records, and decides no function's or route's state.

### Changed

- **The `full` tarballs now also need libgbm** (`libgbm1` on Debian and Ubuntu, `mesa-libgbm` on
  Fedora), which `dsisee` and `dsido` link for `--buffers dmabuf`. `dsitell` and `dsido-uinput` do not.
  The `portable` tarballs still need nothing.
- **The helper crate `lamco-dmabuf-read` is 0.4.3.** Only the documentation of its one entry changed: The
  `SAFETY:` argument of `with_descriptor_of` now states why the call is sound for each kind of caller.
  Its code, its entry and its method are as in 0.4.2. The toolkit's own `--buffers dmabuf` no longer
  calls it (its buffers are read through libgbm's mapping), so its one caller is again the screen cast's
  stream reader.
- **`dsitell health` and `dsisee check` say what the rows of buffers with no marker held**, the same
  line `dsitell glass` prints, as a statement on those buffers' records.
- The timing figures of ext-image-copy-capture are named with `dmabuf` for a capture whose frames were
  copied into DMA-BUFs (`ext_image_copy.dmabuf.request_to_ready`, `ext_image_copy.cursor.dmabuf.*`,
  `glass.animation.ext_image_copy.dmabuf.*`, `ext_image_copy.dmabuf.marker_read`), so `dsitell compare`
  and `dsitell matrix`, which pair figures by name, never set one beside a figure of shared memory, and
  `dsitell timing --series` follows them under those names. A capture of shared memory, and one of an
  earlier release, keep the names they had.
- A capture of a command that records for a window now begins and ends with a `machine_state` record and
  lists `machine-state` among its dissectors, so the index of every other record of such a capture is
  one higher than it was in a capture of release 0.4.2. The format's version is unchanged.
- **`dsitell` says what is the case of a capture file it cannot read.** A file that is not there, one that
  is empty and one whose JSON ends before the document does were reported as a file that cannot be read
  or is not JSON. Each is now said as what it is, with when a capture comes to be at its path: A capture
  is written whole when its command ends, which with `--duration` is after the time asked for, and only
  one taken with `--soak` is written as it goes. This is what `dsitell glass`, `loop` and the other
  commands that pair captures met when one of the two was still being taken. The exit code is 2 as
  before, and the `kind` of the JSON error is `unreadable` or `not_a_capture` as before.
- `CAP-012`'s explanation names the ext-image-copy route, whose DMA-BUFs are mapped through libgbm,
  beside the portal route's helper; its meaning, a mapping the instrument asked for was refused, is the
  same.
- The call into the helper crate moved from the screen cast's stream reader to
  `transport/dmabuf_rows`, and the rule of which DMA-BUF is read through the helper is one function
  (`marker_read::through_helper`). The portal route reads what it read before.
- The manifest asks `rustix` for its `param` feature, which reads the tick rate and adds no crate.
- The stored captures `wlroots-sway.json`, `pair-sway-before.json`, `pair-sway-after.json` and
  `cosmic-capture-dmabuf.json` carry ext-image-copy presentation times one second earlier, before the
  arrival of each record as a time on the monotonic clock is. Every interval between them is as it was.
- `Cargo.lock` takes `pin-project-lite` 0.2.19 in the place of 0.2.17, which was withdrawn from crates.io.
  No other entry of the lock file changed.
- **The README's record of what has been run** gains the runs of 2026-12-04 and 2026-12-05 on
  cosmic-comp 1.0.0, labwc 0.20.3, GNOME Shell 51.1 and KDE Plasma 6.8, each with the commit of the
  development tree it was made with, and its list of what has not been run is narrowed to match.

### Fixed

- **ext-image-copy-capture declares the buffer damaged only for its first frame.** Every frame request
  used to send `damage_buffer` for the whole buffer, which says the client changed all of it. The
  instrument never writes into its buffer, and a compositor that echoes a client's damage, as cosmic-comp
  does, then reported the whole buffer damaged on every frame, so the damage and the pacing of such a
  capture showed the instrument's own declaration. `capture` now has `damage_buffer`, true only for the
  first frame into a buffer. Captures of earlier builds have every frame declared, and their damage
  figures on such a compositor say so.
- **A presentation time that cannot be on the clock it is said to be on is left out, counted and said.**
  On cosmic-comp 1.0.0 a frame of ext-image-copy-capture-v1 with no damage carries a time read from the
  wall clock (about 1.8e9 seconds), while a frame with damage carries the monotonic clock the protocol
  names, so `ext_image_copy.presentation_interval` mixed the two. Every lens now holds such a time to one
  rule, `timing::OneClock::NOT_AFTER_ARRIVAL`: A time on `CLOCK_MONOTONIC` cannot be later than the
  instrument's arrival stamp of the record that carried it. A time that is later is left out of every
  figure built on it, no interval is taken across it, and each output that left one out says how many and
  why: `dsitell timing` (`left_out` on a line, or the figure under "Not computed" when every time was),
  the frame timing of `capture probe` (`presentation_times_left_out`), `dsitell glass` (a figure's
  `left_out`), `dsitell loop` (`presented_left_out`), the summary of `dsido screen animate` and
  `dsitell timing --series animation.presented_interval`. The rule is applied to ext-image-copy's
  `presentation_time` and to the `presented` times of the witness and the animation where the compositor
  named clock id 1. wlr-screencopy's ready time "may have an arbitrary offset at start" and names no
  clock, so nothing of it is left out. The dissectors record every time as it came.
- **A statement's text lists at most twelve ranges of records.** `dsitell health` and `dsisee check`
  named every record a statement rests on, and a finding such as `CAP-015` on a cosmic-comp capture rests
  on about 15,000 records that are not consecutive. The text now names the first twelve ranges and how
  many records remain. The JSON report keeps every index.

### Security

- **Three dependencies moved past published advisories**, in the lock file only:
  - `serde_json` 1.0.149 to 1.0.157 (RUSTSEC-2026-0650, -0649, -0659). The first is a stack overflow when
    parsing a `Value` from untrusted input, and `dsitell` parses capture files that others send.
  - `anyhow` 1.0.102 to 1.0.105 (RUSTSEC-2026-0190, unsoundness in `Error::downcast_mut`, which this code
    does not call).
  - `rustix` 1.1.4 to 1.1.6 (RUSTSEC-2026-0486, in the extended attribute calls, which this code does not
    make).

  `chrono` is reported unmaintained (RUSTSEC-2026-0543), with no fixed release; it is still used.

## [0.4.2] - 2026-12-04

### Changed

- **The helper crate is now `lamco-dmabuf-read`.** It was `dsi-dmabuf-read`. The name is the only thing
  that changed: Its directory, its package and its library carry the new one, and its entry and method are
  as they were. It is renamed before its first publication on crates.io, where a name is permanent, to
  carry the prefix the other crates of Lamco Development have and to keep it from reading as a crate for
  the display panel bus, which the letters DSI name in Linux graphics. The programs do what those of
  0.4.1 do.
- **Both crates are published on crates.io,** `lamco-dsi-tools` and `lamco-dmabuf-read`, from the public
  repository at this release's tag. `cargo install lamco-dsi-tools --features portable` installs the four
  programs.

## [0.4.1] - 2026-12-04

A corrections release. The programs do what those of 0.4.0 do; only the version they report differs.

### Changed

- **The README's record of what has been run** was behind the runs. Its table gains the runs made from
  2026-11-28 to 2026-11-29 that it lacked (long runs, keyboard layouts, a window and the cursor captured
  alone, touch by both routes on GNOME Shell and KWin, the idle inhibitor against a real lock, the cursor
  as metadata, and markers read from the DMA-BUFs of a graphics driver), the runs of the builds for
  64-bit ARM, and the runs of release 0.4.0 on GNOME Shell 50.1 and KWin 6.8.2. Twelve statements that
  something had never been run are removed or narrowed, and a new list, "Not recorded either way", holds
  what the record of the runs does not settle.
- **libpipewire:** The README said the `full` set needs libpipewire 0.3.65 or later. It does not build
  against 0.3.65. It is built against 1.4.2, and a build against 1.4.2 has run with 1.0.5 and 1.6.0.
- **The `ready` request of libei** is still not run on a desktop: The two desktops release 0.4.0 was
  run on announced their devices at version 2 of `ei_device`. The README says so.
- **The website.** The README and the manifest name <https://lamco.ai/products/lamco-dsi-tools/> and its
  documentation.
- `docs/reference/display-configuration.md` says Mutter's `ApplyMonitorsConfig` has been called on GNOME
  Shell 48.7.

## [0.4.0] - 2026-12-04

The first release. The README lists every command with what it does, and its table under "What has been
run on a real desktop" says which commands were run, on which desktop and when, which were never run,
and which the record of the runs does not settle.

### Added

- **`dsisee`**, which watches. It reads and records and has no command that injects input or changes a
  setting. Its commands record the portal and its interfaces, the PipeWire graph and the profiler's
  driver cycles, the compositor's identity and its Wayland globals, the login sessions, and the draft
  interface `org.freedesktop.RemoteDesktop1` as a service's own introspection declares it. It opens a
  libei connection through the RemoteDesktop portal and records its life and its events, opens an
  InputCapture session up to its barriers without enabling it, and opens a window that records the
  keyboard, pointer and touch events delivered to it. It captures the screen through
  ext-image-copy-capture-v1, wlr-screencopy or the ScreenCast portal, watches the clipboard through
  ext-data-control-v1, wlr-data-control or the portal's Clipboard interface, records every output
  through each interface that describes it, reads the audio part of the PipeWire graph, and listens on
  a sink's monitor. `observe` runs every dissector that shows no dialog, needs no privilege and has no
  side effects, and `check` does the same and prints the health summary of that capture.
- **`dsido`**, which drives. Every command changes the machine and writes a capture of what it did.
  It injects input through libei, through the wlroots virtual keyboard and pointer, and through a
  kernel uinput device, with one vocabulary on every route (`key`, `text`, `click`, `move`, `scroll`
  and `touch`), and sends the action an injection capture recorded again. It enables an InputCapture
  session, makes marked content the clipboard's selection, changes an output's mode, scale or
  transform and puts it back (through wlr-output-management, Mutter's DisplayConfig or KWin's
  kde_output_management_v2), presents marked frames in a window at a set rate, plays a marked sound
  into a sink, puts a processor or memory load on the machine, and holds the idle inhibitors of logind
  and of the session's screen saver service.
- **`dsido-uinput`**, the helper `dsido kernel inject` starts. It is the only program that opens
  `/dev/uinput`. It takes no arguments, reads one request, and refuses to run set-user-ID.
- **`dsitell`**, which interprets. It reads capture files and connects to nothing. `health` gives each
  function's state with the records it rests on, and the findings. `timing` gives every duration a
  capture supports. `loop`, `glass`, `clipboard` and `audio` pair two or three captures into a closed
  loop: Input to event, input to pixels, a selection set and read back, and a marker played and heard.
  `compare` says what differs between two captures, `matrix` sets several side by side, `replay` reads
  a capture again with the lenses of the build at hand, `bundle` writes a redacted copy of one
  capture, `scrub` redacts a directory of captures as one set, and `findings` prints the catalog.
- **Redaction**, in `bundle` and `scrub`: Fifteen kinds of value are replaced with keyed placeholders,
  among them login and host names in any case, user, group and session identifiers, home directories
  (also with escaped slashes), the machine identifier in each spelling, and MAC, IPv4, IPv6 and mail
  addresses told by their shape. Every key, text value and text byte value of a record is searched.
  `SECURITY.md` states each rule and what is kept. The superuser is never replaced (the login name
  `root`, the user and group identifier 0 and the home directory `/root`), so a bundle still says
  what belongs to the superuser, and the health summary of a bundle still tells whether its user may
  open `/dev/uinput`. A value left inside a longer word is counted, and
  the command's last line says so. `scrub` takes a long run's stream (`.jsonl`) by its content.
- **libei version 3 of `ei_device`**: The client library is `reis` 0.7.1, which announces it. A device
  at that version is resumed by a compositor on libeis only after the client's `ready`, which the
  library does not send, so `dsisee eis probe`, `dsisee eis observe` and `dsido eis inject` send it for
  each such device and record it as `device_ready_sent`, with two stamps. `device_added` holds the
  device's `ei_device_version`. This has not been run on a desktop; the README says what would
  confirm it.
- **The capture format**, `schema_version` `v1`: One JSON document, or lines of JSON for a long run,
  that holds the environment, each dissector with its outcome, and the records. Every record carries
  the instrument's arrival time and any time the protocol gave, labeled with its clock. A build
  refuses a capture in a version it does not read. The format is described in
  `docs/reference/capture-format.md`.
- **The findings catalog**, listed in `docs/reference/findings.md`. A finding's identifier does not
  change meaning once released.
- **Long runs**: `--soak` on the commands that take it writes the capture as it goes, with the
  machine's state beside the records. A command that records for a window also follows the display
  session, so that a capture says when the session was locked or idle.
- **Build features**: `eis` (the default), `capture`, `input`, `kernel`, `clipboard`, `outputs` and
  `pipewire`, with the sets `portable` (everything that links no system library, which builds as a
  static program) and `full` (`portable` and `pipewire`, which links libpipewire-0.3).
- **The helper crate `dsi-dmabuf-read`**, the one place with `unsafe` code. It maps a DMA-BUF
  read-only and copies rows out of it, for reading a screen marker from a screen cast's buffer.

- **Man pages and shell completions**: A page for each program and each of its commands under
  `doc/man/`, and completions for bash, zsh and fish under `completions/`, generated from the
  command definitions and held to them by a test.

### Known limits

- A `portable` build, which is what a static program is, records a screen cast's stream as not read
  and ends `dsisee audio stream` and `dsido audio play` as not available. Reading the stream, which
  is the capture route of GNOME and KDE, needs a build with the `pipewire` feature.
- Several commands and options have not been run on a real desktop. The README lists them under its
  table of runs.
