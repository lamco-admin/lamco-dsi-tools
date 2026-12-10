# Findings reference

This page is generated from the catalog in `src/lens/findings.rs` by `dsitell findings --markdown`. Do not edit it by hand: A test fails when it and the catalog disagree.

A finding is one thing `dsitell health` tells a person about a capture. Each has an identifier that never changes meaning once released, a severity, the indexes of the records it rests on, and an explanation. A finding that is retired keeps its number, which is not used again.

Severities:

| Severity | Meaning |
|---|---|
| `info` | Worth knowing. It limits nothing. |
| `notice` | It limits what can work on this machine, or what could be examined. |
| `problem` | Something that is there does not work, or a function has no route. |

A finding does not set the exit code of `dsitell health`. The states of the functions do; see `exit-codes.md`.

## Summary

| Identifier | Severity | Finding |
|---|---|---|
| `ENV-001` | notice | A compositor version command gave no answer |
| `ENV-002` | notice | The capture does not fully name its clock |
| `SES-001` | notice | The session's type is not Wayland |
| `SES-002` | notice | A graphical login session is locked |
| `SES-003` | notice | No graphical login session is active |
| `SES-004` | notice | A property of a login session could not be read |
| `WL-001` | problem | No Wayland display in this session |
| `WL-002` | problem | The Wayland display did not answer |
| `WL-003` | problem | WAYLAND_DISPLAY names a socket that does not exist |
| `PORTAL-001` | problem | The portal frontend is not running and nothing would start it |
| `PORTAL-002` | notice | The portal has no RemoteDesktop interface |
| `PORTAL-003` | notice | The RemoteDesktop interface is older than version 2 |
| `PORTAL-004` | notice | The portal has no ScreenCast interface |
| `PORTAL-005` | info | A portal backend descriptor is for another desktop |
| `PORTAL-006` | problem | The portal frontend did not describe itself |
| `PORTAL-007` | info | A command's own call started the portal |
| `PORTAL-008` | info | The portal frontend had not been started |
| `PORTAL-009` | notice | A restore token was sent and the permission dialog was shown all the same |
| `PORTAL-010` | info | A restore token was accepted: The session started without a dialog |
| `PW-001` | problem | pw-dump could not read the PipeWire graph |
| `PW-002` | notice | The PipeWire profiler counted xruns |
| `PW-003` | notice | pw-dump printed malformed JSON, and part of it was skipped |
| `CAP-001` | problem | No screen capture route was found |
| `CAP-002` | problem | A capture through ext-image-copy-capture produced no frame |
| `CAP-003` | problem | A capture through wlr-screencopy produced no frame |
| `CAP-004` | problem | A screen cast through the portal delivered no buffer |
| `CAP-005` | problem | Opening the screen cast through the portal failed |
| `CAP-006` | notice | The screen cast's PipeWire stream was not read |
| `CAP-007` | notice | Marked frames are missing from what a capture route delivered |
| `CAP-008` | notice | A screen marker was found in a captured buffer and could not be decoded |
| `CAP-009` | notice | Buffers of a capture could not be read for markers |
| `CAP-010` | notice | A virtual monitor was asked for and the portal gave none |
| `CAP-011` | problem | A virtual output was still there after its session was closed |
| `CAP-012` | notice | The instrument's own mapping of a DMA-BUF was refused |
| `CAP-013` | notice | The cursor was asked for as metadata and no buffer carried any |
| `CAP-014` | problem | The compositor refused a DMA-BUF made to its own constraints |
| `CAP-015` | notice | The compositor sent presentation times that cannot be on the clock it names |
| `INPUT-001` | problem | No input route was found |
| `INPUT-002` | problem | The libei connection closed while it was being watched |
| `INPUT-003` | notice | No libei device was resumed |
| `INPUT-004` | problem | Opening the libei connection failed |
| `INPUT-005` | problem | Input could not be injected through a route |
| `INPUT-006` | notice | An injection route refused the injector |
| `INPUT-007` | notice | Some characters of an injected text have no key |
| `INPUT-008` | notice | The uinput node is there and this user may not open it |
| `INPUT-009` | notice | The InputCapture portal took no pointer barrier |
| `INPUT-010` | problem | The InputCapture session failed |
| `INPUT-011` | notice | An injector sent nothing, since no witness window had the keyboard focus |
| `INPUT-012` | notice | A touch was asked for where there is no touchscreen to send it through |
| `INPUT-013` | notice | A touch was sent to a position in no region of its device |
| `CLIP-001` | problem | No clipboard route was found |
| `CLIP-002` | info | The compositor offers no data-control protocol |
| `CLIP-003` | problem | A clipboard dissector or driver failed |
| `CLIP-004` | notice | A selection's content did not arrive whole |
| `CLIP-005` | problem | The portal started a session with the clipboard not enabled |
| `CLIP-006` | problem | A clipboard driver could not write its content |
| `OUT-001` | problem | An output interface was read and described no output in use |
| `OUT-002` | notice | No interface that changes an output was found |
| `OUT-003` | problem | An output change failed after its test had succeeded |
| `OUT-004` | problem | An output was not put back in its prior state |
| `OUT-005` | notice | The compositor refused an output change at its test |
| `OUT-006` | info | An output's scale is a fraction, and wl_output gives a whole number |
| `OUT-007` | problem | A display configuration service D-Bus lists could not be started |
| `OUT-008` | notice | The display configuration interface is not as this build expects, so nothing was applied |
| `OUT-009` | notice | KWin refused an output change when it was applied |
| `AUDIO-001` | notice | The PipeWire graph holds no audio sink |
| `AUDIO-002` | notice | A default audio device names a node that is not in the graph |
| `AUDIO-003` | problem | An audio stream of the instrument failed |
| `AUDIO-004` | problem | A stream on a sink's monitor delivered no buffer |
| `AUDIO-005` | problem | A marker that was expected was not heard on the sink's monitor |
| `SOAK-001` | notice | A figure had stalls: Lengths more than ten times its median |
| `SOAK-002` | notice | The capture rate fell during the run |
| `SOAK-003` | notice | A long run ended early: Its file reached the size cap |
| `SOAK-004` | notice | The capture stream was not closed |
| `SOAK-005` | notice | The session was locked or idle during the run |
| `SOAK-006` | notice | The session was locked or idle although an idle inhibitor was held |

## ENV: The capture and the machine it was taken on

### ENV-001: A compositor version command gave no answer

Severity: `notice`

Raised when: A `compositor_version` record names a command and holds its output as not read.

The toolkit asks a compositor for its version by running the compositor's own programs. One of them was not installed, exited with an error or printed nothing usable, so the version it would have given is not in the capture. The record holds the command and the reason.

What to do: Install the compositor's control program if it is missing, or read the version another way and state it beside the capture.

### ENV-002: The capture does not fully name its clock

Severity: `notice`

Raised when: The capture header has no machine identifier or no boot identifier.

Times in a capture are readings of one machine's clock since one boot. Without both identifiers there is no way to tell whether two captures share a clock, so `dsitell timing` will not combine this capture with another.

What to do: Check that /etc/machine-id and /proc/sys/kernel/random/boot_id were readable where the capture was taken. A container often hides the first.

## SES: The login session

### SES-001: The session's type is not Wayland

Severity: `notice`

Raised when: The `XDG_SESSION_TYPE` record holds a value other than `wayland`, or says the variable is not set.

The capture was taken from a process that is not in a Wayland session: an X11 session, a console, or a remote shell. The Wayland interfaces this toolkit examines belong to a Wayland session, so most of them will be reported absent.

What to do: Run dsisee from a terminal inside the Wayland session you want examined.

### SES-002: A graphical login session is locked

Severity: `notice`

Raised when: A logind `session_state` record of class `user` and type `wayland`, `x11` or `mir` has `locked_hint` true.

systemd-logind reports the session as locked. Compositors commonly stop or blank screen capture and refuse injected input while the lock screen is up, so what was observed may describe the lock screen and not the desktop.

What to do: Unlock the session and take the capture again.

### SES-003: No graphical login session is active

Severity: `notice`

Raised when: The logind dissector ran and no `session_state` record of class `user` and type `wayland`, `x11` or `mir` has `active` true.

systemd-logind lists no graphical session in the foreground. The desktop may be on another virtual terminal, at the login screen, or not started. A compositor that is not in the foreground does not draw, and capture and input wait until it is.

What to do: Switch to the graphical session, or log in, and take the capture again.

### SES-004: A property of a login session could not be read

Severity: `notice`

Raised when: A logind `session_state` record holds `class`, `type`, `active`, `state` or `locked_hint` as not read.

systemd-logind listed the session and did not give one of its properties. The record holds the reason in the place of the value. What that property would have said is not known: A session whose `active` was not read is counted neither as in the foreground nor as in the background, and one whose class or type was not read is not counted as graphical or as anything else.

What to do: Check `loginctl show-session <id>` as the same user. The record's reason says whether the read was refused or the property does not exist in this version of systemd.

## WL: The Wayland display

### WL-001: No Wayland display in this session

Severity: `problem`

Raised when: The `WAYLAND_DISPLAY` record says the variable is not set, and no registry was read.

Nothing told this process where a Wayland compositor listens, so no compositor could be asked anything. Every function and route that goes through the Wayland display is not examined in this capture, which says nothing about the desktop: A compositor may be running, as one is when the capture is taken over a remote shell.

What to do: Run dsisee inside the Wayland session. Over a remote shell, export WAYLAND_DISPLAY and XDG_RUNTIME_DIR of the session first.

### WL-002: The Wayland display did not answer

Severity: `problem`

Raised when: The `wayland-registry` dissector's outcome is failed, refused or timed out.

The display socket exists and reading the compositor's registry through it went wrong. A compositor that has hung, or a socket left behind by one that exited, does this.

What to do: Check that the compositor is running and responsive. The dissector's detail holds the error.

### WL-003: WAYLAND_DISPLAY names a socket that does not exist

Severity: `problem`

Raised when: The `WAYLAND_DISPLAY` record holds a value, and the `wayland-registry` dissector's outcome is not available.

The session variable points at a display, and the socket it names was not found, so no compositor could be reached. The variable is stale, or XDG_RUNTIME_DIR points somewhere else.

What to do: Compare WAYLAND_DISPLAY and XDG_RUNTIME_DIR with the sockets in the session's runtime directory.

## PORTAL: The XDG desktop portal

### PORTAL-001: The portal frontend is not running and nothing would start it

Severity: `problem`

Raised when: The portal `frontend` record has `has_owner` false and `activatable` false, or a `frontend_activation` record is followed by a `frontend` record that still has `has_owner` false.

No process owns org.freedesktop.portal.Desktop on the session bus, and the capture shows that none would be started: D-Bus does not list the name among those it can start a program for, or dsisee asked D-Bus to start it and the name still had no owner. Screen capture and input through the portal cannot start until xdg-desktop-portal runs. On GNOME and KDE that is the only route for both. A portal that is only idle, which D-Bus lists as activatable, is PORTAL-008 and no problem.

What to do: Check that xdg-desktop-portal is installed and that the session's D-Bus sees its service file: `systemctl --user status xdg-desktop-portal`, and `busctl --user list --activatable`. The `frontend_activation` record, when there is one, holds the error D-Bus gave.

### PORTAL-002: The portal has no RemoteDesktop interface

Severity: `notice`

Raised when: The portal frontend is running, its interfaces were read, and none is org.freedesktop.portal.RemoteDesktop.

The frontend exports an interface only when a backend implements it. Without RemoteDesktop there is no libei input through the portal. The wlroots portal backend does not implement it; input on those desktops goes through the virtual keyboard and pointer protocols.

What to do: On GNOME or KDE, install the desktop's own portal backend (xdg-desktop-portal-gnome or xdg-desktop-portal-kde).

### PORTAL-003: The RemoteDesktop interface is older than version 2

Severity: `notice`

Raised when: The `interface` record for org.freedesktop.portal.RemoteDesktop holds a version below 2.

ConnectToEIS, the method that hands out a libei connection, was added in version 2 of the interface. An older portal has RemoteDesktop sessions and no libei.

What to do: Update xdg-desktop-portal and the desktop's portal backend.

### PORTAL-004: The portal has no ScreenCast interface

Severity: `notice`

Raised when: The portal frontend is running, its interfaces were read, and none is org.freedesktop.portal.ScreenCast.

No backend that implements screen casting is in use, so capture cannot go through the portal and PipeWire. Where the compositor advertises a capture protocol of its own, that route is unaffected.

What to do: Install the portal backend that matches the desktop, and check which backend the portal configuration selects.

### PORTAL-005: A portal backend descriptor is for another desktop

Severity: `info`

Raised when: A `backend` record from a .portal file lists `UseIn` names, and none of them is in the value of the `XDG_CURRENT_DESKTOP` record.

A backend is installed whose descriptor says it is meant for a desktop other than the one this session names. That is normal on a machine with several desktops installed. It matters only if the portal ends up using such a backend, which this capture does not show.

### PORTAL-006: The portal frontend did not describe itself

Severity: `problem`

Raised when: The portal `frontend` record has an owner, and an `interfaces` record says the introspection could not be read.

A process owns the portal's bus name and did not answer when asked which interfaces it exports. The frontend is starting, has hung, or is waiting for a backend that does not answer.

What to do: Check `journalctl --user -u xdg-desktop-portal` for a backend that timed out.

### PORTAL-007: A command's own call started the portal

Severity: `info`

Raised when: A `frontend_before` record of a dissector or an injector that opens a portal session has `had_owner` false and `start_requested` true.

The portal was not running when a dissector or an injector that has to call it began, and it asked D-Bus to start it before its first call. The portal's being up afterwards is therefore the instrument's doing and not how the session was found. The time D-Bus took is the step `portal_activate_portal`, apart from `portal_connect_portal`, and a first start is slower than a call to a portal that is already running.

What to do: Nothing needs doing. To time the session against a portal that is already up, run the command a second time.

### PORTAL-008: The portal frontend had not been started

Severity: `info`

Raised when: The portal `frontend` record has `has_owner` false and `activatable` true, and the capture holds no `frontend_activation` record.

No process owned org.freedesktop.portal.Desktop when the capture was taken, and D-Bus lists the name as activatable. The portal is started on demand, by D-Bus, when a program first calls it, so this is how a session looks in which nothing has used the portal yet, a freshly started one for example. It says nothing against the desktop. dsisee starts nothing unless it is told to, so the portal and every route through it are not examined in this capture, and none of them is called absent.

What to do: To have the portal examined, take the capture with `--wake-portal` (or `--wake-services`), which starts the portal as a first caller would and records how long that took.

### PORTAL-009: A restore token was sent and the permission dialog was shown all the same

Severity: `notice`

Raised when: A `sources_requested` or `devices_requested` record of `portal-screencast`, `eis` or `inject-eis` holds `restore_token_sent` true, and the session's `portal_start` step took one second or longer, or ended in a fault of the kind `timed_out` or `refused`.

A restore token asks the portal to start a session without asking a person. The portal's own description says what it does when it will not: The token is ignored and the person is prompted as usual. `Start` succeeds either way, and the instrument cannot see a dialog, so this is read from how `Start` went. A `Start` that was not answered before the wait for a person ran out, or that was cancelled, is one only a dialog explains. A `Start` that was answered is judged by its length against one threshold: A person is taken to need at least one second to answer a dialog. That threshold is an assumption of this tool and not a measurement, and the statement names the length it was held against. A token is refused when it was used before, since each is good for one session, when the permission was revoked, or when what was shared is no longer there.

What to do: Take the session once more with `--persist` and the same `--restore-token` file, answer the dialog, and use the token that run writes. A token is spent by being sent, so a file that was copied, or used by two runs at once, holds one the portal has already taken.

### PORTAL-010: A restore token was accepted: The session started without a dialog

Severity: `info`

Raised when: A `sources_requested` or `devices_requested` record of `portal-screencast`, `eis` or `inject-eis` holds `restore_token_sent` true, and the session's `portal_start` step was answered in under one second.

The session sent the restore token of an earlier one, and `Start` was answered sooner than a person is taken to need to answer a dialog, which is one second. That threshold is an assumption of this tool and not a measurement: The instrument cannot see a dialog, so the judgment rests on the length of `Start`, which the statement names. The step is timed as `start_with_token`, apart from a `start` that waited for a person, and it is time the stack took.

## PW: PipeWire

### PW-001: pw-dump could not read the PipeWire graph

Severity: `problem`

Raised when: The `pipewire-graph` dissector's outcome is failed, refused or timed out.

pw-dump is installed and reading the graph went wrong, which is what happens when no PipeWire daemon is running in the session and none is started for its socket. The records do not hold whether the daemon was running before pw-dump connected, nor whether its socket is one systemd starts it for. Screen capture through the portal delivers its frames over PipeWire and cannot work without it, so that route is reported broken where the portal offers ScreenCast.

What to do: Check `systemctl --user status pipewire`.

### PW-002: The PipeWire profiler counted xruns

Severity: `notice`

Raised when: A `profiler.driver` record has an `xrun_count` above zero.

The count is PipeWire's own: cycles in which a node did not finish in time. It is a running total since the graph started, so it says that xruns have happened, and not that they happened during the capture.

What to do: Run `dsisee pipewire probe` for a longer window to see whether the count rises.

### PW-003: pw-dump printed malformed JSON, and part of it was skipped

Severity: `notice`

Raised when: The `pipewire-graph` dissector recorded `dump_malformed`.

pw-dump printed values inside an object with no key in front of them, which is not JSON. PipeWire 1.4.9 has been seen to do this in an object's `params`. The graph was read with those values left out, and the record lists each one with its line and the object it was in. Everything else is recorded as printed. What the skipped values stood for is not known, so the objects named may be missing a parameter.

What to do: Run `pw-dump` by hand and look at the lines the record names. `dsisee pipewire diagnose` prints them.

## CAP: Screen capture

### CAP-001: No screen capture route was found

Severity: `problem`

Raised when: Every capture route with a dissector is absent: The registry has no ext-image-copy-capture manager with an output source manager and no wlr-screencopy manager, and the portal has no ScreenCast interface.

A desktop offers screen capture through a Wayland protocol the compositor advertises, or through the ScreenCast portal and PipeWire. GNOME and KDE offer only the second. This capture shows neither.

What to do: Install and start the portal backend for the desktop, or use a compositor that advertises a capture protocol.

### CAP-002: A capture through ext-image-copy-capture produced no frame

Severity: `problem`

Raised when: The `ext-image-copy` dissector failed, or it ran and recorded capture requests with no `ready` event.

The compositor advertises the protocol, the instrument asked for frames, and none arrived. The `failed` records hold the reason the compositor gave for each, and the dissector's detail holds an error of the session as a whole.

What to do: Run `dsisee capture observe` for the full record of the session, and check that the output is on.

### CAP-003: A capture through wlr-screencopy produced no frame

Severity: `problem`

Raised when: The `wlr-screencopy` dissector failed, or it ran and recorded `capture_output` requests with no `ready` event.

The compositor advertises zwlr_screencopy_manager_v1, the instrument asked for frames, and none arrived. A `failed` record means the compositor gave up on that frame; the protocol sends no reason with it. A request with neither `ready` nor `failed` after it was still waiting when the window ended. The dissector's detail holds an error of the run as a whole.

What to do: Run `dsisee capture observe --route wlr-screencopy` for the full record of each frame, and check that the output is on.

### CAP-004: A screen cast through the portal delivered no buffer

Severity: `problem`

Raised when: The `portal-screencast` dissector ran, the portal answered `Start` with at least one stream, no `pipewire_stream` record says the stream was not read, and there is no `buffer` record.

The ScreenCast session was started, the portal named a PipeWire node, and no frame arrived from it while the instrument was watching. The `state_changed` records hold the states the stream went through, and an error when PipeWire gave one: A stream that never reached `streaming` did not agree on a format or was not linked. A compositor sends a buffer when the screen changes, so a stream that reached `streaming` on a screen where nothing moved can also look like this.

What to do: Run `dsisee capture observe --route portal` with a longer --duration while something on the screen changes, and read the `state_changed` and `param_changed` records.

### CAP-005: Opening the screen cast through the portal failed

Severity: `problem`

Raised when: The `portal-screencast` dissector's outcome is failed, which is also how a session ends that the portal answered `Start` for with no stream (the `start_listed_no_stream` record), or the dissector ran and its records hold no stream.

The ScreenCast session went wrong after the dissector was started: Creating the session, selecting the sources, starting it or opening the PipeWire remote returned an error, or the session started and listed nothing to read. This is not a declined dialog, which is reported as refused, and not an unanswered one, which is reported as timed out.

What to do: The dissector's detail names the step that failed. Check that the cursor mode and source types asked for are among those the portal lists as available.

### CAP-006: The screen cast's PipeWire stream was not read

Severity: `notice`

Raised when: The `portal-screencast` dissector ran and recorded a `pipewire_stream` whose `buffers` are not read.

The portal session was opened and the portal named a PipeWire node, and the instrument read nothing from it. The record holds the reason. A build of dsisee without the `pipewire` feature has no PipeWire client, because the client links libpipewire, which a statically linked build does not have. A build with the client writes this record when the client could not connect to the remote or to the stream. The portal half of the route was exercised and the PipeWire half was not, so the route is reported present and not working.

What to do: Read the reason in the record. Where it names the `pipewire` feature, take the capture with a build of dsisee that has it.

### CAP-007: Marked frames are missing from what a capture route delivered

Severity: `notice`

Raised when: A capture taken with `--read-markers` holds `marker_read` records of one route and one emitter whose decoded counters, in the order their buffers arrived, step over one counter or more.

A window of the toolkit draws a screen marker whose counter goes up by one with each frame it commits, and the capture read that counter in each buffer. Between two counters it decoded, others were never decoded: Frames the window committed that the capture did not show. The capture route dropped them, or the compositor never presented them because a later commit replaced each before it was shown, which a window that commits faster than the output refreshes brings about by itself, or a buffer showed one and its marker could not be decoded. This capture alone cannot tell the first two apart. The capture of the window that drew the markers holds the compositor's presentation feedback for each frame, and `dsitell glass` given both counts only the frames that were presented and not captured as dropped by the route.

What to do: Run `dsitell glass <the window's capture> <this capture>`. With `dsido screen animate`, keep --rate at or below the output's refresh rate, so that the compositor presents every frame.

### CAP-008: A screen marker was found in a captured buffer and could not be decoded

Severity: `notice`

Raised when: A `marker_read` record holds the outcome `not_decodable`.

The reader found a marker's two finder rows and its two rails in the buffer, and the cells between them did not carry a valid check value, read from the top or from the bottom. Something covered part of the marker in that frame (the pointer, another window, a notification), or the buffer shows the output rotated, or a compositor effect such as dimming or a color filter moved a cell across the middle of the range. The record holds where the block was found and a confidence: A low one means a cell was near the middle. No counter is taken from such a buffer, so it is paired with no frame.

What to do: Keep the pointer and other windows off the marker in the window's top left corner, capture an output that is not rotated, and take the capture again.

### CAP-009: Buffers of a capture could not be read for markers

Severity: `notice`

Raised when: A `marker_read` record holds the outcome `not_read`.

The capture was asked to read its buffers' pixels and could not read these. The record holds the reason. The usual one is a screen cast whose buffers are DMA-BUFs: A buffer is read where the PipeWire client library mapped it, which it does not for a DMA-BUF its producer did not mark mappable, and through the instrument's helper only when the stream's format is fixed on the linear modifier, in a build that has the helper, and without `--no-dmabuf-map`. A format that names no modifier but the implicit one, and one fixed on any other modifier, is never read as rows. Another reason is a pixel format the reader does not know, which is never read as if it were one it does. The buffers themselves arrived and are timed as ever. Only what they showed is unknown.

What to do: For a screen cast, take the capture again with `--modifiers linear`, which has the compositor fix the format on the layout the helper reads, or with `--memory-buffers`, which asks it for buffers in shared memory. Each is another path through the compositor than the one first taken, and the capture's `stream_connect` record says which was asked for.

### CAP-010: A virtual monitor was asked for and the portal gave none

Severity: `notice`

Raised when: The `sources_requested` record of `portal-screencast` names the source type `virtual`, and either every `stream` record names a source type and none is `virtual`, or a `stream` record names none, an `output_watch` record lists the outputs, and the capture holds no `output_appeared` record.

The source type `virtual` asks the desktop to make a monitor for the session, which is what a remote desktop server with no screen of its own needs. The portal answered `Start` with a stream that is not one: It says it is of another type, or it says no type and no new `wl_output` appeared while the session lived. A portal backend that does not offer the type does this, as does a person who picks a real monitor in a dialog that offers both. The `source_types_available` record says whether the portal lists `virtual` at all.

What to do: Read `source_types_available`. Where it does not hold `virtual`, this desktop's portal backend makes no virtual monitor. Where it does, take the capture again with `--source-types virtual` alone, so that the dialog offers nothing else.

### CAP-011: A virtual output was still there after its session was closed

Severity: `problem`

Raised when: An `output_watch_end` record of `portal-screencast` holds `session_closed` true and a `remaining` list that is not empty.

A `wl_output` global appeared while a session that asked for a virtual monitor lived. The instrument closed the session, the portal answered the `Close`, and the output had not been removed when the watch stopped looking, which is `removal_wait_ms` after the close. A virtual monitor that outlives its session stays in the desktop's layout, where windows can be placed on a screen nobody can see. The record cannot tell an output that is removed later from one that never is.

What to do: Run `dsisee output observe` and see whether the output named in `remaining` is still listed. If it is, logging out removes it, and the compositor's log may say why the session's end did not.

### CAP-012: The instrument's own mapping of a DMA-BUF was refused

Severity: `notice`

Raised when: A `marker_read` record holds the outcome `not_read` and a `read_path`.

The instrument was to map a DMA-BUF read-only to read its rows. On the portal route its helper maps a buffer the PipeWire client library did not map, of a stream whose format is fixed on the linear modifier, and copies its rows between two `DMA_BUF_IOCTL_SYNC` calls (`read_path` "helper mmap, read-only, synced"). On ext-image-copy-capture a buffer the instrument allocated with `--buffers dmabuf` is mapped through libgbm's own `gbm_bo_map` (`read_path` "libgbm map (gbm_bo_map), read-only"); a capture of a build before 2026-12-04 used the helper there too. The kernel, libgbm or the buffer's driver refused a step of that, or the buffer was not as large as its size and stride say, and the record's reason holds which: The call, and the error it answered with. A driver may let no client map its buffers, which is a property of that driver and no fault of the capture. The frame arrived and is timed as ever; what it showed is unknown, which `CAP-009` says too.

What to do: Take the capture again with `--memory-buffers` on the portal route, which asks the compositor for buffers in shared memory, or with `--buffers shm` on ext-image-copy-capture. Keep this capture: The reason it holds says what the driver refused.

### CAP-013: The cursor was asked for as metadata and no buffer carried any

Severity: `notice`

Raised when: The `sources_requested` record of `portal-screencast` names the cursor mode `metadata`, at least one `buffer` record is there, and none has a `Cursor` block among its `metas`.

A screen cast asked for the cursor as metadata gets it beside the frames, in a metadata block of each buffer, so that a consumer can draw the cursor itself and move it without a new frame. The stream delivered buffers and none of them had the block, so a consumer of this stream sees no cursor at all: It is not in the frames either, since metadata was the mode asked for. The portal lists the cursor modes it offers in `AvailableCursorModes`, which the `portal` dissector records, and a producer adds the block only when the stream's consumer asks for it in the buffer parameters, which the `stream_update_params` record shows the instrument did. The capture cannot say whether the pointer was over the source at all while it ran.

What to do: Take the capture again with the pointer moving over what is shared, and compare it with one taken with `--cursor-mode embedded`. If the block is still missing, the capture's `stream_update_params` and `sources_requested` records are what to send the compositor's developers.

### CAP-014: The compositor refused a DMA-BUF made to its own constraints

Severity: `problem`

Raised when: A `buffer_not_made` or `cursor.buffer_not_made` record of `ext-image-copy` holds the step `compositor`.

With `--buffers dmabuf` the instrument makes the buffer a frame is copied into as a DMA-BUF: On the render node whose device number the capture session named in `dmabuf_device`, in a format the session named in a `dmabuf_format` event, allocated through libgbm with exactly the modifiers that event listed. It handed the buffer over through `zwp_linux_dmabuf_v1`, and the compositor answered with `failed`, or ended the connection with a protocol error. A compositor that names constraints for a client's DMA-BUF and refuses one made to them gives a client that copies into a graphics buffer no way to capture. The record's reason holds the compositor's answer, and the record beside it the device, the format and the modifiers.

What to do: Read the session's `dmabuf_device` and `dmabuf_format` records against the `buffer_not_made` record: The modifier libgbm chose is one the session offered. Take the capture again with `--buffers shm` to see whether the route works for a client of shared memory, and send both captures to the compositor's developers.

### CAP-015: The compositor sent presentation times that cannot be on the clock it names

Severity: `notice`

Raised when: A `presentation_time` or `cursor.presentation_time` record of `ext-image-copy`, or a `presented` record of `input-witness` or `animate-screen` whose `clock_id` is the instrument's clock (1, `CLOCK_MONOTONIC`), holds a time later than the record's own `instrument_arrival_ns`.

ext-image-copy-capture-v1 says a frame's presentation time is in the system's monotonic time, and wp_presentation has the compositor name the clock of its times by id. The compositor runs on the same machine and sends the time before the record that carries it arrives, and the instrument stamps that arrival from `CLOCK_MONOTONIC`, so a time on that clock is never later than the stamp. These times are, so they were read from another clock; a time of about 1.8e9 seconds is the wall clock. cosmic-comp 1.0.0 sent such times for frames with no damage, which it completes at once, and times on the monotonic clock for frames with damage. Every figure that rests on these times leaves them out and says how many: `presentation_interval` takes no interval that reaches across one, and the legs of `dsitell glass` and `dsitell loop` that end or begin at the compositor's time take no span from one. The capture still holds each time exactly as it came. wlr-screencopy names no clock for its time and is not held to this.

What to do: Read the records the statement lists: The times and the arrival stamps beside them show which frames carried another clock, and the `damage` records of the same frames whether they were the frames with no damage. Send the capture to the compositor's developers with the protocol's words on the clock.

## INPUT: Input

### INPUT-001: No input route was found

Severity: `problem`

Raised when: Every input route with a dissector is absent: The portal has no RemoteDesktop interface of version 2 or later, and the registry has neither the virtual keyboard nor the wlroots virtual pointer manager.

Input reaches a desktop through libei by way of the RemoteDesktop portal, through the wlroots virtual keyboard and pointer protocols, or through the kernel. This capture shows neither of the first two, which are the routes a program of the session's user injects through. The kernel's uinput node is read as well and does not stand in for them: It is on nearly every machine and needs rights the session's user lacks, so its being there says nothing about whether a program can drive this desktop.

What to do: Install and start the portal backend for the desktop. On a wlroots compositor, check that the virtual input protocols are enabled.

### INPUT-002: The libei connection closed while it was being watched

Severity: `problem`

Raised when: The `eis` dissector ran and recorded `disconnected` or `stream_closed`.

The connection was opened through the portal and ended before the observation window did. The record says how the end was seen. No cause is named: One capture does not tell a compositor ending the connection from a portal session ending. A `stream_closed` record with `how` `portal_session_closed` and no `detail`, about a millisecond after the handshake, was written by a build from before 2026-11-26 that ended the session itself, and says nothing about the desktop.

What to do: Run `dsisee eis probe` with a longer --duration for when it closes, measured from the handshake and from the last device event.

### INPUT-003: No libei device was resumed

Severity: `notice`

Raised when: The `eis` dissector ran, the connection stayed open, and no `device_resumed` record exists.

libei accepts input only for a device the compositor has resumed. The connection was open for the whole window and the compositor resumed none, so nothing could have been sent through it in that time. The statement says which of two things was seen, and they are not the same. With no `seat_added` record the compositor announced no seat at all, so there was nothing to announce a device on: The connection was accepted and then left idle. With a seat, the statement gives how long after the handshake the seat and the first device came, and the devices were announced and left paused. A connection with no seat has been seen on KDE 6.5.6 while another libei client was connected, where a second run minutes later was given a seat and three devices, so one capture with no seat does not show that the desktop never gives one.

What to do: Run `dsisee eis observe` for a longer window to see whether a seat and devices are announced and resumed later. Where no seat was announced, look for another libei client of the same portal that is still connected (a remote desktop server, another run of this tool), end it, and run `dsisee eis probe` again.

### INPUT-004: Opening the libei connection failed

Severity: `problem`

Raised when: The `eis` dissector's outcome is failed.

The portal session or the libei handshake went wrong after the dissector was started. This is not a declined dialog, which is reported as refused, and not an unanswered one, which is reported as timed out.

What to do: The dissector's detail names the step that failed.

### INPUT-005: Input could not be injected through a route

Severity: `problem`

Raised when: The outcome of an injector (`inject-eis`, `inject-wlr` or `inject-kernel`) is failed or timed out.

`dsido` tried to send input through the route and the route went wrong after it was reached: No libei device with the needed interface was resumed, the compositor raised a protocol error on a virtual device, or the uinput helper could not create or write its device. This is not a refusal, which is reported as refused, and not a route that is not there, which is reported as not available. No step record is in the capture, since a route that fails hands back none.

What to do: The injector's detail names what failed. `dsisee input routes` says what each route offers on this desktop.

### INPUT-006: An injection route refused the injector

Severity: `notice`

Raised when: The outcome of `inject-wlr` or `inject-kernel` is refused.

The route is there and said no. On the wlroots route the compositor answered `unauthorized` to creating a virtual keyboard, which is how it refuses a client it does not let inject keys. On the kernel route the helper may not open /dev/uinput as the user it ran as, or was started set-user-ID, which it does not allow. A declined permission dialog on the libei route is a person's answer and does not raise this.

What to do: For the kernel route, start the helper as a user that may open /dev/uinput, for example with `--elevate-with sudo`. For the wlroots route, see the compositor's configuration of who may use the virtual keyboard.

### INPUT-007: Some characters of an injected text have no key

Severity: `notice`

Raised when: An injector's `action` record holds a `skipped` that is not empty.

Text is typed as the keys that produce it on a layout: The US layout, from one table every route shares, or on the wlroots route the layout named with --layout, from a table generated from xkeyboard-config's symbols. A character the layout's table has no key for was refused and left out, so what was typed is shorter than what was asked for. The record holds both, and names each refused character with why: The layout has no key for it, or has it only on a dead key, which types nothing by itself, and no sequence of keys is composed.

What to do: Send the missing characters another way, type text the layout holds, or on the wlroots route name a layout that has them with --layout.

### INPUT-008: The uinput node is there and this user may not open it

Severity: `notice`

Raised when: The `kernel-input` dissector recorded /dev/uinput as present, and its owner and mode with the `instrument_user` record do not let that user write it.

Injection through the kernel needs /dev/uinput opened for writing. By the node's mode bits the user the capture was taken as cannot, so `dsido kernel inject` run as that user would be refused. Only the mode bits were read: An access control list on the node could still grant it.

What to do: Start the helper as a user that may open the node, for example with `dsido kernel inject --elevate-with sudo`.

### INPUT-009: The InputCapture portal took no pointer barrier

Severity: `notice`

Raised when: The `input-capture` dissector ran and no `barrier` record has `accepted` true.

A session was opened and a barrier was asked for on every edge of every zone the portal reported. The portal answered every one as failed, or reported no zone to put one on. Without a barrier nothing can activate the session, so input capture cannot begin on this desktop as it is.

What to do: Read the `zone` and `barrier` records: A zone set with no zone, or zones whose every edge is shared with another, leaves no place for a barrier.

### INPUT-010: The InputCapture session failed

Severity: `problem`

Raised when: The `input-capture` dissector's outcome is failed, or its `enable` record holds an answer that is not `ok`.

The portal exports InputCapture and a call of the session went wrong: Creating or starting it, reading the zones, setting the barriers, taking the libei socket, or enabling. This is not a declined dialog, which is reported as refused.

What to do: The dissector's detail, or the `enable` record, names the call that failed.

### INPUT-011: An injector sent nothing, since no witness window had the keyboard focus

Severity: `notice`

Raised when: An injector's `witness_wait` record holds `focused` false.

The command was told to wait for a witness window (`--wait-witness`) and none said it had the keyboard focus before the wait ended, so nothing was sent: Keys sent then go to whatever has the focus. This is about where the focus was and says nothing of the injection route, whose state it leaves as it was. A compositor gives a new window the focus or does not, and one that has just shown a permission dialog may leave it with the window that had it before. The witness asks to be activated, with the launcher's token when it was given one and otherwise with a token asked for without an input serial, which a compositor is free to treat as a request for attention only.

What to do: Give the witness window the focus, by a click or from the desktop's window list, and send again. `dsisee input witness --wait-focus <duration>` holds its own window open until the focus comes, and its `focus_waited` record says whether it did.

### INPUT-012: A touch was asked for where there is no touchscreen to send it through

Severity: `notice`

Raised when: An injector whose `action` record names the action `touch` is listed as not available.

`dsido <route> inject touch` sent nothing, because the route, or the session it opened, has no touchscreen. On the wlroots route that is how the route is made: Its two protocols create a virtual keyboard and a virtual pointer, and neither sends a touch. On the libei route it is one of two things, and the injector's outcome says which: The portal's Start answered without the touchscreen the session selected (the `devices_granted` record holds both), or the session was given it and no libei device announced `ei_touchscreen` in the time allowed. The finding says what is missing for touch. It changes nothing about the route as a way for keys and the pointer, and the route's state is not decided by it.

What to do: Send the touch through another route: `dsido kernel inject touch` makes a touchscreen device in the kernel, and needs the right to open /dev/uinput. `dsisee input routes` says, for each route, what it has for touch.

### INPUT-013: A touch was sent to a position in no region of its device

Severity: `notice`

Raised when: A touch step of an injector holds `in_region` false: The libei route sent a `touch_down` or a `touch_motion` at a position that is inside none of the regions its `device_used` record lists, or the device listed none.

A libei touchscreen takes positions in logical pixels inside its regions, and the protocol's text for `ei_touchscreen.down` has a touch that goes down outside them discarded, with the later motions of the same touch, and says nothing of it to the sender. `dsido eis inject touch` lays the extent over the bounding box of the device's regions, so a position comes to be outside every region only where the regions leave a gap inside that box, as two outputs of unequal height do, or where the device announced no region at all. The step's record holds where the position was sent (`sent_x`, `sent_y`) and how it was placed, and the device's record the regions. The finding says the touch was sent where the protocol discards it. Whether the compositor did discard it is not in the capture, and the route's state is not decided by it.

What to do: Read the regions in the `device_used` record and name a position inside one: `--extent` as the size of the bounding box (`regions_bounds`) makes `--at` the layout's own position. A device with no region is the compositor's to explain.

## CLIP: The clipboard

### CLIP-001: No clipboard route was found

Severity: `problem`

Raised when: Every clipboard route is absent: The registry has neither ext_data_control_manager_v1 nor zwlr_data_control_manager_v1, and the portal has no Clipboard interface with a RemoteDesktop interface beside it.

A program with no window in focus reaches the clipboard through one of two data-control protocols or through the portal's Clipboard interface, which belongs to a RemoteDesktop session. This capture shows none of the three. The core clipboard protocol is still there for a program whose own window has the focus, which is not what a remote desktop server or a clipboard manager is.

What to do: Install and start the portal backend for the desktop, or use a compositor that advertises a data-control protocol.

### CLIP-002: The compositor offers no data-control protocol

Severity: `info`

Raised when: The registry was read and holds neither ext_data_control_manager_v1 nor zwlr_data_control_manager_v1.

The compositor hands the selection to no client that lacks the focus. This is how GNOME is built. The one route to the clipboard for such a program is then the portal's Clipboard interface, on a RemoteDesktop session, and using it shows a permission dialog each time a session is started.

### CLIP-003: A clipboard dissector or driver failed

Severity: `problem`

Raised when: The outcome of a clipboard watcher (`ext-data-control`, `wlr-data-control` or `portal-clipboard`) or of a clipboard driver (the same names after `set-`) is `failed` or `timed_out`, and it was not the command's own limit that ended it.

The route was reached and went wrong: The compositor raised a protocol error, the connection broke, or the portal answered a call with an error. The outcome's detail holds what was said, and the records the mechanism had made until then are in the capture.

What to do: Read the detail of the outcome. Run `dsisee clipboard routes` to see what the desktop advertises for each route.

### CLIP-004: A selection's content did not arrive whole

Severity: `notice`

Raised when: A `received` record of a clipboard watcher holds `complete` false: The read ended at the size limit, at its time limit, with the command's window, or with an error.

The watcher asked for a selection's content and the source did not deliver all of it. The record's `ended` says how the read ended, and its length and fingerprint are of the bytes that did arrive. A source that is slow to answer, as a program is while it converts an image, is the usual reason for a time limit; the content is then not what the selection holds.

What to do: Raise --read-timeout or --max-bytes and read again, or ask for another mime type with --mime.

### CLIP-005: The portal started a session with the clipboard not enabled

Severity: `problem`

Raised when: A `clipboard_enabled` record of `portal-clipboard` or `set-portal-clipboard` holds `enabled` false.

The clipboard was asked for on a RemoteDesktop session with RequestClipboard, the session was started, and the portal's answer to Start says the clipboard is not enabled. Nothing can be read or set through the session. A backend that does not implement the clipboard answers this way, and so does a person who leaves the clipboard unchecked in a dialog that offers the choice.

What to do: Check that the portal backend of the desktop implements the Clipboard interface, and that the clipboard was allowed in the dialog.

### CLIP-006: A clipboard driver could not write its content

Severity: `problem`

Raised when: A `send` or `selection_write_done` record of a clipboard driver holds `bytes_written` as not read.

A reader asked for the content the driver had put on the clipboard, and writing it into the pipe failed. The record holds the error. The reader then got none or part of the content.

What to do: Read the error in the record. A reader that closes its end early gives a broken pipe, which is the reader's doing.

## OUT: Outputs

### OUT-001: An output interface was read and described no output in use

Severity: `problem`

Raised when: An output dissector ran and its records describe no output with a current mode.

The interface answered and what it sent names no output that is showing a mode. A session whose outputs are all disabled reads this way, and so does an answer of a shape this toolkit does not know, for the two D-Bus interfaces whose answers are read by the place of each value.

What to do: Read the records of the dissector. For Mutter and KScreen, compare the raw answer with what `dsisee output observe` lists.

### OUT-002: No interface that changes an output was found

Severity: `notice`

Raised when: The registry holds neither zwlr_output_manager_v1 nor kde_output_management_v2, and neither org.gnome.Mutter.DisplayConfig nor org.kde.KScreen has an owner on the session bus.

An output's mode, scale and transform are changed through one of three interfaces, each of one family of desktops, and this capture shows none. The outputs can be read, through wl_output, and not resized by a program.

### OUT-003: An output change failed after its test had succeeded

Severity: `problem`

Raised when: A `set-wlr-output` or `set-mutter-display-config` capture holds an applied configuration whose answer is not `succeeded` or `returned`, or the outcome of one of the three output drivers is `failed` or `timed_out`.

The desktop said it would take the configuration and then did not, or gave no answer. The capture holds each request and each answer with its time, and `state_after` says whether the output is as it was.

What to do: Read `state_after` in the capture. If `restored` is false, set the output back by hand; `state_before` holds what it was.

### OUT-004: An output was not put back in its prior state

Severity: `problem`

Raised when: A `state_after` record of `set-wlr-output`, `set-mutter-display-config` or `set-kde-output` holds `restored` false.

`dsido output set` applies the state it read first again when it is done, on every route. Here the output's state after that is not what it was, or is not shown to be: The desktop refused the restoring configuration, did not answer it, or took it and reports another state.

What to do: Set the output back by hand. The `state_before` record holds its mode, scale, transform and position.

### OUT-005: The compositor refused an output change at its test

Severity: `notice`

Raised when: A `set-wlr-output` or `set-mutter-display-config` capture holds a tested configuration whose answer is not `succeeded` or `returned`.

The change was tested before anything was applied, and the desktop answered that it would not take it. Nothing was changed. A scale or a mode the output cannot show is the usual reason. wlr-output-management gives none; Mutter answers its `verify` with an error whose text the answer's record holds. KWin's protocol has no test, so this is never raised on that route.

### OUT-006: An output's scale is a fraction, and wl_output gives a whole number

Severity: `info`

Raised when: A head of `wlr-output-management` has a scale that is not a whole number, and the `wl_output` of the same name has one.

wl_output carries the scale as an integer, so a client that sizes itself from it alone gets a fractional output wrong. The logical size xdg-output gives, and the fractional scale protocol, are what carry the real factor.

### OUT-007: A display configuration service D-Bus lists could not be started

Severity: `problem`

Raised when: A `service` record of `mutter-display-config` or `kscreen` shows a bus name with no owner that D-Bus lists as activatable, a `service_activation` record shows the instrument asking D-Bus to start it, and the name has no owner afterwards.

The desktop's display configuration service is started on demand, by its first caller. The instrument asked for that start, as a settings program would, and no program came to own the name. Whatever changes an output through this interface would meet the same failure.

What to do: Read the `service_activation` record for what D-Bus answered, and the session's journal for the service's own error.

### OUT-008: The display configuration interface is not as this build expects, so nothing was applied

Severity: `notice`

Raised when: An `interface_described` record of `set-mutter-display-config` holds `as_expected` false.

Before it changes anything on GNOME, `dsido output set` reads the description `org.gnome.Mutter.DisplayConfig` gives of itself and holds the signatures of `GetCurrentState` and `ApplyMonitorsConfig` against the ones it was written to, which are those of Mutter's published interface file. Here they differ, or a method is missing. A configuration built for other argument types could be read by the service as something else, so the command applied nothing and ended as refused. The record holds each signature as the service gave it.

What to do: Compare the record's signatures with `data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml` of the Mutter version in use. A difference means this build has to be brought up to that version of the interface before it changes an output there.

### OUT-009: KWin refused an output change when it was applied

Severity: `notice`

Raised when: A `set-kde-output` capture holds an applied configuration, of the purpose `apply`, that was answered with `configuration.failed`.

`kde_output_configuration_v2` has no request that tests a configuration, so on KWin the first the instrument hears of a change the compositor will not take is the answer to applying it. KWin answered `failed`. From version 12 of the protocol it sends a reason before that, which the `configuration.failure_reason` record holds. The prior state was applied again all the same, and `state_after` says whether the output is as it was.

## AUDIO: Audio

### AUDIO-001: The PipeWire graph holds no audio sink

Severity: `notice`

Raised when: The `pipewire-graph` dissector ran and no node's `media.class` is `Audio/Sink` or `Audio/Duplex`.

Nothing in the graph can be played to. A machine with no sound device reads this way, and so does a session whose session manager has not made the devices' nodes: PipeWire runs the graph, and WirePlumber or another session manager fills it.

What to do: Check that a session manager (wireplumber) is running in the session, and that the machine has a sound device.

### AUDIO-002: A default audio device names a node that is not in the graph

Severity: `notice`

Raised when: The `default` metadata object holds `default.audio.sink` or `default.audio.source`, and no node of the graph has that name.

The session manager records which sink and which source are the defaults by node name. The name it holds is of no node the dump lists, which is the case just after a device is unplugged and before a new default is chosen.

### AUDIO-003: An audio stream of the instrument failed

Severity: `problem`

Raised when: The outcome of `audio-monitor-stream` or of `play-audio-marker` is `failed` or `timed_out`, and it was not the command's own limit that ended it.

The PipeWire daemon was reached, and the stream that listens on a sink's monitor, or the one that plays the marker, went wrong: The stream entered its error state, the connection reported an error, or the graph did not ask for the buffers of the run. The outcome's detail holds what was said, and the records the stream had made until then are in the capture, the states it went through among them.

What to do: Read the detail of the outcome and the `state_changed` records. Run `dsisee audio observe` to see which sinks the graph holds and which is the default.

### AUDIO-004: A stream on a sink's monitor delivered no buffer

Severity: `problem`

Raised when: The `audio-monitor-stream` dissector ran and the capture holds no `buffer` record of it.

A capture stream was connected to a sink's monitor for the window asked for and nothing arrived on it. A sink that plays nothing is expected to run once a stream is linked to its monitor, and to deliver silence, so no buffer at all points at a stream that was not linked or was never started, or at a sink that is not running. The `state_changed` and `link` records say how far it came.

What to do: Read the states the stream went through. If no `link` record is there, the session manager connected the stream to nothing: Check that it is running and that the node named with --node exists.

### AUDIO-005: A marker that was expected was not heard on the sink's monitor

Severity: `problem`

Raised when: The `detector` record of `audio-monitor-stream` holds an `expected` count, and the capture holds fewer `marker_detected` records.

`dsisee audio stream --expect` was told how many markers `dsido audio play` would play while it listened, and its detector found fewer in the samples of the sink's monitor. Either the sound did not reach the sink the watcher listened on, or it arrived changed beyond recognition, or it was played outside the watcher's window. The two captures together say which: `dsitell audio` pairs each marker played with the marker heard.

What to do: Run `dsitell audio <play capture> <stream capture>`. Check that both streams were linked to one node, and that the watcher was started before the driver and ran until after it.

## SOAK: Long runs and what a figure did over time

### SOAK-001: A figure had stalls: Lengths more than ten times its median

Severity: `notice`

Raised when: A figure that can be followed over time has at least 100 lengths in the capture, and at least one of them is longer than ten times the median.

A distribution's median and 95th percentile say how a figure usually was. A stall is what they hide: One interval between frames, or one request that took, many times as long as the rest. Ten times the median is a definition and not a judgment, and it is applied only from 100 lengths, since among a handful one long length is not told from the spread. The finding names the figure, the count, the threshold and the longest length with when it ended, and rests on the records that ended the longest ones. Whether a stall is the desktop's is not decided here: The instrument's own process may have been kept from running, which a capture taken beside a `dsido load` is exposed to by design.

What to do: Run `dsitell timing <capture> --series <figure> --bucket 10s` to see where in the run the stalls lie and whether they come round. Compare with a capture of an idle machine with `dsitell compare`.

### SOAK-002: The capture rate fell during the run

Severity: `notice`

Raised when: For a figure that counts what a capture route delivers, the capture holds at least eight whole buckets of ten seconds, and the median count of the last quarter of them is under 80 percent of the median count of the first quarter.

A capture that delivers fewer frames at the end of a run than at its start is slowing down, or what it captures changed less often. The two cannot be told apart from a capture alone: A route that follows damage delivers a frame when the screen changes. Where `dsido screen animate` ran for the whole run, its own capture says whether the change kept its rate, and the fall is then the route's. The first bucket and the one the run ended in are left out, since neither is whole. Eighty percent is a stated rule and not a measurement.

What to do: Run `dsitell timing <capture> --series <figure> --bucket 10s` for the count of each bucket, and the same on the animation's capture for `animation.commit_interval`.

### SOAK-003: A long run ended early: Its file reached the size cap

Severity: `notice`

Raised when: The capture was read from a stream whose closing line says the run ended because the file reached its size cap.

A run taken with `--soak` writes its capture as it goes and ends itself when the file reaches the size given with `--soak-cap`, 4 GiB unless another was named. The capture is whole as far as it goes and its closing line is there, but it does not cover the time that was asked for: Every figure of it is of a shorter run, and a rate that would have fallen later is not in it.

What to do: Take the run again with a larger `--soak-cap`, or with `--soak-cap 0` for none, on a file system with room for it.

### SOAK-004: The capture stream was not closed

Severity: `notice`

Raised when: The capture was read from a stream that has no closing line.

A run taken with `--soak` writes its closing line when it ends by itself, by its time limit or by a signal it can catch. A stream without one was written by a run that was killed or that crashed, or is still being written. Its records are read as far as they go, and a last line that is not whole is left out. What the closing line would hold is not known: How each dissector ended, the instrument's own processor time, and the end of the window, which is then taken to be the arrival of the last record and says so in its stamp's role.

What to do: If the run is still going, read the file again when it has ended. Otherwise the capture is what was recorded until the run was killed.

### SOAK-005: The session was locked or idle during the run

Severity: `notice`

Raised when: The `session-state` records of the capture, which a command that records for a window writes of the display session, hold a time in which logind's `LockedHint` or `IdleHint` was true, its `Active` was false, or an output's `output_power_mode` was `off`.

A desktop that has seen no input for a while locks the session and switches the display off. A capture route then delivers the lock screen, or a frame a second, or nothing, and a window of the toolkit is no longer presented. Every figure taken across such a time holds lengths that are the session's doing: One long stall where the display went off, and a rate that fell. The finding states each span as offsets from the start of the capture with what was so in it, and SOAK-001, SOAK-002 and CAP-007 say when their own evidence lies in one. Each of the four signs is what logind or the compositor said, at the time the instrument heard it. A desktop that sets none of them leaves no span, so a capture without this finding is not shown to have had a person at it; one whose watch could not follow the session says that in the summary. The session is the display session, the one the compositor runs in, and the summary says how it was found. A capture of a build from before 2026-11-28 followed the session of the instrument's own process, which from a remote shell is another: Such a capture without this finding says nothing of the display.

What to do: Take the run again with the session held awake: `dsido session inhibit --duration <longer than the run>` beside it, or `dsido screen animate --inhibit-idle`. To read this capture without the span, run `dsitell timing <capture> --series <figure> --exclude-locked`.

### SOAK-006: The session was locked or idle although an idle inhibitor was held

Severity: `notice`

Raised when: A capture holds an `inhibitor` record with `held` true, written by `dsido session inhibit` or by `dsido screen animate --inhibit-idle`, and its `session-state` records hold a time that began after it, and before its `inhibitor_released`, in which `LockedHint` or `IdleHint` was true or an output's power was `off`.

The command took an idle inhibitor and the service gave one, and the session went idle, locked or blanked while it was held. The desktop's idle handling does not honor that interface, or something locked the session that no inhibitor covers: A person, a lid, a policy. logind's `idle` inhibitor holds off logind's own idle action and nothing else by its manual, and what a session's screen saver service does with a request is the desktop's to decide. The finding names the interface that gave the lock and the span, and rests on the two records. The span is the display session's, as for SOAK-005.

What to do: Read the `inhibitor` records for which interface gave a lock and the `inhibitor_names` record for the services the session had. If only logind gave one, the desktop's own service is the one that is honored there. Set the desktop's lock and blanking timers off for the run, or keep input arriving.
