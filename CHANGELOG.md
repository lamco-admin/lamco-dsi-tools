# Changelog

All notable changes to lamco-dsi-tools are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). A version names the toolkit: The programs
`dsisee`, `dsido`, `dsitell` and `dsido-uinput` are released together. The helper crate
`lamco-dmabuf-read` (`dsi-dmabuf-read` before 0.4.2) has a version of its own, which moves only when the
crate changes, so the two need not stay equal.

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
