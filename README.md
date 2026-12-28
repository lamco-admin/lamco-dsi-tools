# lamco-dsi-tools

A toolkit that measures and diagnoses how programs see and control a Linux desktop: Screen capture, input,
clipboard, session state, audio and displays, with timing for each.

Its page is <https://lamco.ai/products/lamco-dsi-tools/>, and the documentation is at
<https://lamco.ai/products/lamco-dsi-tools/docs/>.

DSI stands for desktop session interfaces: The interfaces a program uses to see and control a Linux desktop.

## Install

### A release tarball

Each release on the [releases page](https://github.com/lamco-admin/lamco-dsi-tools/releases) has a
tarball named `lamco-dsi-tools-<version>-<target>.tar.gz` for each of its targets. The release's
notes say which targets it has. A tarball holds the four programs, `dsisee`, `dsido`, `dsitell` and
`dsido-uinput`, with this README, the changelog, the security policy and the two license files.

| Target | Feature set | What it needs to run |
|---|---|---|
| `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` | `portable` | Nothing. The programs are statically linked and can be copied to any Linux machine of that architecture |
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | `full` | glibc 2.34 or later, libpipewire-0.3 (`libpipewire-0.3-0` on Debian and Ubuntu, `pipewire-libs` on Fedora), and, since 0.5.0, libgbm (`libgbm1` on Debian and Ubuntu, `mesa-libgbm` on Fedora) |

```bash
tar -xzf lamco-dsi-tools-<version>-<target>.tar.gz
cd lamco-dsi-tools-<version>-<target>
./dsisee --version
```

Run them from there, or copy them to a directory on your `PATH`. Keep `dsido-uinput` in the directory
`dsido` is in, which is where `dsido kernel inject` looks for it. The tarball also holds a man page
for each program and each of its commands under `doc/man/`, and completions for bash, zsh and fish
under `completions/`.

The two differ in one thing. A static program cannot link libpipewire, so a `portable` program does
not read a screen cast's stream, which is how the screen is captured on GNOME and KDE:
`dsisee capture observe` opens the portal's session there and records each stream as not read, with
the reason. Its two audio commands,
`dsisee audio stream` and `dsido audio play`, end as not available, and so does `--buffers dmabuf` of
the two `capture` commands, which allocates through libgbm. Everything else is in it. The
`full` programs do all of it. On GNOME or KDE, take a `full` tarball where the machine has the two
libraries, and the `portable` one elsewhere.

The `full` programs are built on Debian 12 against libpipewire 1.4.2, and `dsisee` and `dsido` are
the two that need the library; `dsitell` and `dsido-uinput` do not. A `full` build of 2026-11-27, made
against the same libpipewire 1.4.2, ran with PipeWire 1.0.5 and with 1.6.0; the table under
[What has been run on a real desktop](#what-has-been-run-on-a-real-desktop) says where. The released
programs themselves have not been tried with a libpipewire older than 1.4.2.

### Verifying a download

A release also has `SHA256SUMS`, one file over every tarball, with its signature `SHA256SUMS.asc`, and
a signature beside each tarball (`.tar.gz.asc`). They are made with the release key of Lamco
Development LLC, whose fingerprint is `CA11F781516743D5D9A1A12F17B95B68A50CD3A7`; the signing subkey
that `gpg` names in its output is `405CB1E36258DA1DA406A852A236DDB84E0EC96E`.

```bash
gpg --keyserver hkps://keyserver.ubuntu.com --recv-keys CA11F781516743D5D9A1A12F17B95B68A50CD3A7
gpg --verify SHA256SUMS.asc SHA256SUMS            # the list is the one that was signed
sha256sum --check --ignore-missing SHA256SUMS     # the tarball you have is the one in the list
```

### From crates.io

```bash
cargo install lamco-dsi-tools --features portable
```

That builds and installs `dsisee`, `dsido`, `dsitell` and `dsido-uinput` from source, and needs Rust 1.89
or later. `--features portable` is every feature that links no system library; without it only the
default feature is built, which leaves several commands out. `--features full` adds the PipeWire
client and the DMA-BUFs of `--buffers dmabuf`, and then the build needs libpipewire's and libgbm's
development files, `pkg-config` and libclang, as [Building](#building) says. The crate is published from
this repository at each release's tag. The helper crate it depends on with the `pipewire` feature,
`lamco-dmabuf-read`, is published beside it.

### From source

Building needs Rust 1.89 or later and, for every feature set but `full`, nothing else.

```bash
git clone https://github.com/lamco-admin/lamco-dsi-tools.git
cd lamco-dsi-tools
cargo build --release --features portable    # every command that links no system library
cargo build --release --features full        # and the PipeWire client and libgbm; needs their development files
```

The programs are written to `target/release/`. A plain `cargo build --release` builds the default
feature alone, which leaves several commands out. [Building](#building) has the table of features,
and what the `full` set needs installed.

## Quick start

One command watches and writes one file. It reads and records only: It injects nothing, changes no
setting and shows no dialog.

```bash
dsisee check --out capture.json                  # run every dissector that may run, print the health summary
dsitell health capture.json                      # the same summary, read from the file
dsitell bundle capture.json --out bundle.json    # a redacted copy, fit to attach to a report
```

`capture.json` is the capture: Everything the desktop said, as records, with the health summary beside
them. `dsitell` reads it later, on any machine, and needs no desktop. `dsisee check` exits 0 once it has
printed the summary, whatever the summary says; `dsitell health` exits 1 when a function is broken.

The dissectors that show a permission dialog, the screen cast session and the libei connection among
them, are listed as skipped. `dsisee check --allow-dialogs --out capture.json` runs them too, and a
person has to answer each dialog.

The capture holds private details of the machine, the login name and the host name among them. The
bundle replaces those with placeholders and is what to attach when you report a problem. Its redaction
is a best effort, so read the bundle before you post it. [CONTRIBUTING.md](CONTRIBUTING.md) says how to
report a problem and how patches are handled, [SECURITY.md](SECURITY.md) how to report a vulnerability
and what the redaction keeps, and [CHANGELOG.md](CHANGELOG.md) what each release holds.

## What it covers

This README describes what the code does today. Of the functions named above, the toolkit currently covers the
portal, PipeWire, the compositor and its Wayland protocols, the login session, screen capture through
ext-image-copy-capture-v1 and wlr-screencopy, and input in both directions: Injection through libei, through
the wlroots virtual keyboard and pointer and through a kernel uinput device, all with one vocabulary; input
capture through the InputCapture portal; and the closed loop, in which `dsido` injects, a `dsisee` window
records what arrives, and `dsitell` takes the time between the two. On GNOME and KDE, where screen capture
goes through the ScreenCast portal and a PipeWire stream, it opens and records the portal session, and a
build with the `pipewire` feature reads the stream: Its format negotiation, its states and every buffer's
times and description. That feature is off by default because it links libpipewire.

It also covers the clipboard, the outputs and audio. The clipboard is watched and set through
ext-data-control-v1, wlr-data-control and the portal's Clipboard interface, with a closed loop of its own:
`dsido` puts marked content on the clipboard, `dsisee` reads it back, and `dsitell` takes the times, by the
content's fingerprint, since no capture holds the content. The outputs are read through wl_output and
xdg-output, wlr-output-management, KWin's kde_output_device_v2 (as a global for each output or through its
registry), and the display configuration interfaces of
GNOME and KDE on D-Bus, and
changed, tested first where the interface has a test and always put back, through the interface each
desktop has for it: wlr-output-management, Mutter's DisplayConfig on GNOME, and kde_output_management_v2
on KWin. A screen cast session can ask the desktop for a virtual monitor, alone or on the one session
with devices and sources that a remote desktop server opens, and the capture then holds whether an output
appeared for it, how long that took, and whether it was gone afterward. A portal session can ask for a
restore token and send one, so that the start with a token is timed beside the start through the dialog;
a token's text is kept only in the file the user names, and a capture holds its length and hash. Audio is read from the PipeWire
graph: The sinks, sources, streams, links and defaults. It is also timed, in a build with the `pipewire`
feature: `dsido` plays a short marked sound into a sink, `dsisee` listens on the sink's monitor and finds
the marker in the samples, and `dsitell` takes the time from playing to hearing. Neither capture holds any
sound.

Which of this has been run on a real desktop, and which has not, is listed under
[What has been run on a real desktop](#what-has-been-run-on-a-real-desktop).

Every `dsisee` command prints from records: A dissector reads one protocol and records what it saw in that
protocol's own terms, with the time the instrument read it and any time the protocol itself gave. Anything a
command works out from the records (a count, a distribution, a classification) is printed beside them as a
summary and never in their place. A fact that could not be read is recorded as not read, with the reason.

What `dsisee` records is a capture, and a capture is a file. `dsitell` reads captures and nothing else: The
health summary, the findings, the timing report and the redacted bundle are all readings of a file, so they
can be made later, on another machine, and again when the reading improves. Two captures can be compared,
several set side by side in a matrix, a directory of them redacted as one publishable set, and the action
an injection capture recorded sent again on another desktop.

```bash
dsisee observe --out capture.json     # record
dsitell health capture.json           # what works, what is there, what is not, what was not looked at
dsitell timing capture.json           # every duration the capture supports
dsitell bundle capture.json --out bundle.json    # a redacted copy for a bug report
dsisee check                          # the first two in one command

dsisee input witness --duration 60 --out witness.json &    # a window that records what reaches it
dsido wlr inject text "hello" --out inject.json          # send input, and record each step
dsitell loop inject.json witness.json                    # the time from each step to its event

dsido screen animate --rate 60 --out animate.json &                 # a window that changes the screen, a marker in each frame
dsisee capture probe --read-markers --duration 8 --out capture.json # capture it, and read each buffer's marker
dsitell glass animate.json capture.json                             # commit to captured buffer, and frames the route dropped

dsido clipboard set --hold 30 --out set.json &                     # put marked content on the clipboard
dsisee clipboard observe --read --duration 10 --out watch.json    # read it back, by length and SHA-256
dsitell clipboard set.json watch.json                             # the time from set to received

dsisee output observe                                    # every output, through each interface
dsido output set --scale 1.5 --test-only                 # ask the desktop, and change nothing
dsido output set --scale 1.5 --hold 5 --out change.json  # apply, hold, and always put back

# A virtual monitor on the session a remote desktop server opens, and its restore token
dsisee capture observe --route portal --session remote-desktop --source-types virtual \
    --persist permanent --restore-token rd.token --out first.json      # the dialog; a token is kept
dsisee capture observe --route portal --session remote-desktop --source-types virtual \
    --persist permanent --restore-token rd.token --out restored.json   # the token is sent
dsitell compare first.json restored.json                 # Start through the dialog, and with the token
dsisee audio observe                                     # sinks, sources, streams and defaults

dsisee audio stream --duration 10 --expect 5 --out stream.json &   # listen on the default sink's monitor
dsido audio play --repeat 5 --out play.json                        # play five faint markers into it
dsitell audio play.json stream.json                                # the time from playing to hearing

dsitell compare before.json after.json --fail-on health,findings   # what an upgrade changed; 1 on a regression
dsitell matrix sway.json gnome.json kde.json --markdown            # one column per desktop
dsitell replay old-capture.json                                    # an old capture, read by this build
dsitell scrub captures/ --out publishable/                         # the whole set redacted, with a manifest
dsido wlr replay inject.json --out replayed.json                   # the recorded action, sent again here
```

A capture file is created with mode 0600, readable by its owner only, whatever the umask is, since it holds
what the machine said. `dsitell bundle` and `dsitell scrub` write redacted copies to be passed on and keep
the ordinary mode. [SECURITY.md](SECURITY.md) has the detail.

## What has been run on a real desktop

The runs in the first table were made on 2026-11-26 and 2026-11-27, and those in the second from
2026-11-27 to 2026-11-29 (UTC). With the runs of the builds for 64-bit ARM, under them, they are every
run on a real desktop so far. Every machine of the first two tables was a virtual machine with virtual
graphics, but for the rows that name a function of a graphics card, so the times in them set desktops
side by side under equal conditions and describe no real hardware.

| Desktop | Build | What was run |
|---|---|---|
| Sway 1.9 (Ubuntu, PipeWire 1.0.5) | `portable` | `observe`. `wayland diagnose`, `portal diagnose` (also with `--wake-portal`) and `pipewire diagnose`. `capture probe` and `capture observe` over wlr-screencopy. `input routes`. `dsido wlr inject text` with the witness and `dsitell loop`: 32 of 32 steps paired. `dsido wlr replay` with `loop` and `compare`. `clipboard set` and `clipboard observe` over wlr-data-control with `dsitell clipboard`. `output observe`. `output set --scale` with its restore, also when interrupted. `audio observe`. `kernel inject`, refused without rights. `dsitell matrix`, `health` and `timing` on its captures |
| GNOME Shell 48.7 (Debian 13, PipeWire 1.4.2) | `portable` and `full` | `observe`. `portal diagnose`. `eis probe`, with the dialog allowed and with it declined; the connection held, with three devices. `capture observe` over the ScreenCast portal with the PipeWire stream read (`full` build). `dsido eis inject text`: The steps were sent. `session remote-desktop`: Absent |
| KDE Plasma 6.5.6, KWin (NixOS, PipeWire 1.4.9) | `portable` only | `observe`. `wayland diagnose`. `portal diagnose`. `pipewire diagnose`, where a malformed `pw-dump` output was recovered. `eis probe`, with the dialog allowed. `session remote-desktop`: Absent |
| GNOME Shell 48.7, on 2026-11-27 | `full` | The libei inject loop with the witness: 10 of 10 steps paired. `audio stream`, `audio play` and their pairing: 3 of 3 markers heard. `output observe` through Mutter's interface. `clipboard routes` |
| KDE Plasma 6.8.2 (KDE neon, PipeWire 1.6.0, xdg-desktop-portal 1.18.4), on 2026-11-27 | `full`, built against libpipewire 1.4.2 | `capture observe` over the ScreenCast portal with the stream read: 14 buffers. The libei inject loop with the witness: 10 of 10. `clipboard set` and `clipboard observe` over ext-data-control with their pairing. The audio loop: 3 of 3. `output observe`, which read wl_output only |
| Sway 1.9, on 2026-11-27 | `full` for the audio loop | `observe` after the change to bounded round trips. `kernel inject` with rights against the witness: 10 of 10. The audio loop with the `full` build on PipeWire 1.0.5: 3 of 3. `output set`, interrupted and restored. `wlr replay` |

The audio figure on these three machines, about 42.7 ms from playing to hearing on each, was measured on
null sinks. It equals two quanta of 1024 frames at 48 kHz, so it describes the graph and no hardware.

The runs from 2026-11-27 to 2026-11-29 (UTC), by what was measured:

| What was run | Where, and what the run is known to have given |
|---|---|
| Input to pixels: `dsido screen animate`, `--read-markers`, `dsisee input witness --markers` and `dsitell glass` | Sway 1.9 (wlr-screencopy), cosmic-comp 1.0.0 (ext-image-copy-capture), Mutter 48.7 and KWin 6.8.2 (the portal's stream) |
| `capture probe` over ext-image-copy-capture | COSMIC, cosmic-comp 1.0.0 |
| Captures of a fleet of nine desktops | Mutter 48.7 and 51.0, KWin 6.5.6 and 6.8.2, Sway 1.9, Hyprland 0.56.2, labwc 0.20.3, cosmic-comp 1.0.0, Cinnamon on Wayland |
| A screen cast through the portal with DMA-BUF buffers | KWin 6.7.4, on a function of an Intel Arc Pro B60. 472 of 472 buffers were DMA-BUFs, with the modifier 0x0. Their markers were not read |
| Markers read from the DMA-BUFs of a graphics driver, and input to pixels on them | KWin 6.7.4, on a function of an Intel Arc Pro B60, on 2026-11-29. A screen cast through the portal whose buffers were linear DMA-BUFs (modifier 0x0) that the client library had not mapped: The helper mapped 72 of 72 read-only, a marker was decoded in 64 and none was found in 8. `dsido eis inject` with the witness and `--markers`, and `dsitell glass`: 22 of 22 steps were seen by the window and shown by a captured buffer |
| `dsido output set` | Mutter 48.7 (DisplayConfig) and KWin 6.8.2 (kde_output_management_v2). On each: Applied, restored, and restored after an interrupt |
| A virtual monitor through the portal | Mutter 48.7 and KWin 6.8.2 |
| Restore tokens | Mutter 48.7 and KWin 6.8.2. The dialog was skipped on the second start |
| `dsido input-capture enable` | Mutter 48.7. 3 activations |
| The `kde-output-device` dissector | KWin 6.5.6 and 6.8.2 |
| The portal route of the clipboard | Mutter 48.7. The selection signal was read, in its `(as)` form. The read of the content failed with `EAGAIN`, since GNOME hands back a pipe that is not ready yet. After the read was changed to wait on its pipe, 26 bytes were read through GNOME's portal in 11 ms; the record of that read does not name the GNOME release |
| Touch through the kernel route: `dsido kernel inject touch` with `dsisee input witness` and `dsitell loop`, on 2026-11-28 | Sway 1.9: A tap and a drag delivered, the tap 2 of 2 steps and the drag 22 of 22. GNOME Shell 48.7: The drag delivered, 22 of 22; the witness recorded one touch down, 20 motions and one up, which are the drag's. The tap was reported as 2 of 2 by the build of that day, but its pairing took the drag's events, since that build's pairing had no end: The tap was not delivered |
| Touch through libei: `dsido eis inject touch` with the witness, on 2026-11-28 | GNOME Shell 48.7: The steps were sent and not delivered. The witness's seat gained the touch capability 5.3 ms after the first step was requested |
| The session watch started from an SSH login, on 2026-11-28 | Sway 1.9 and KWin 6.8.2: The watch followed the display session. On KWin it recorded the idle lock at +5:11 |
| Markers read from DMA-BUFs through the helper, on 2026-11-28 | KWin 6.7.4, on a function of an Intel Arc Pro B60, 1920 by 1080, through the portal. 592 of 592 buffers were mapped read-only and every marker was decoded. KWin listed two buffer layouts, linear and implicit, and chose linear whether it was offered both or linear alone |
| Long runs (`--soak`), ten minutes each, on 2026-11-28 | Sway 1.9, one run idle and one with four processors loaded: 36,408 intervals idle and 36,401 loaded, and 1 presented frame missed idle and 0 loaded. The instrument's own memory stayed at 11.2 MB from the first minute to the ninth. A capture that was killed outright was read back and flagged as not closed |
| A long run paired with an animation that ended with it, on 2026-11-28 | Sway 1.9: No false stalls at the end, and no frames missed |
| Long runs on the portal route, ten minutes each beside an animation of 60 frames a second, on 2026-11-28 | GNOME Shell 48.7: 35,922 buffers, no stalls, 68 presented frames missed. KWin 6.8.2: 18,075 buffers and 19 presented frames missed. Five minutes into the run KDE's idle timer locked the session and switched the display off, the capture fell to about two buffers a second, and 183 buffers showed no marker; the stall and rate findings were raised. The session watch was built after this run |
| Keyboard layouts on the wlroots route: `dsido wlr inject` with `--layout` and the witness, on 2026-11-28 | Sway 1.9: Text typed on the German, French, British and US layouts, every key paired by the witness. The session's own layout was unchanged |
| Input to pixels with the focus wait, on 2026-11-28 | KWin 6.8.2: 22 of 22 keys |
| A window captured alone (`--window`) with `--read-markers`, on 2026-11-28 | cosmic-comp 1.0.0 (ext-image-copy-capture): 600 of 600 markers read. An earlier run in which pairing printed nothing was the test reading a file before it was written |
| The cursor's own session (`--cursor`), on 2026-11-28 | cosmic-comp 1.0.0 (ext-image-copy-capture): 17,512 of 17,513 cursor frames held the same bytes as the one before, so the compositor answers a request without waiting for a change |
| The idle inhibitor, on 2026-11-28 | KWin 6.8.2: It held off the lock for a run of 6.5 minutes |
| Touch through the kernel route, again, on 2026-11-29 | GNOME Shell 48.7 and KWin 6.8.2: A tap and a drag delivered on each. On GNOME the witness recorded two touch downs and two touch ups, the tap's and the drag's |
| Touch through libei, again, on 2026-11-29 | GNOME Shell 48.7 and KWin 6.8.2: A tap delivered on each. The seat had touch 37 ms (GNOME) and 42 ms (KWin) before the first step, which is what the wait before the first touch step was added for. The record names no drag on this route |
| The idle inhibitor, on 2026-11-29 | GNOME Shell 48.7: It took both locks it asked for, logind's and the screen saver interface's with a cookie, and gave them back. The idle delay of that machine was zero, so there was no lock to hold off |
| The idle inhibitor and the session watch against a real lock, on 2026-11-29 | GNOME Shell 48.7, set for the run to go idle after 60 seconds and to lock, and put back afterwards. Without the inhibitor the session was locked and idle at 1 minute 55 seconds, the capture stopped delivering, and the stalls were attributed to the locked span. With it the session never locked or went idle: 1,800 buffers every 30 seconds, and no stalls |
| The cursor as metadata (`--cursor-mode metadata`) on the portal route, on 2026-11-29 | KWin 6.8.2: All 20 buffers carried the cursor. Eight pointer moves through the kernel route showed as a change of position in exactly eight buffers. The cursor's image, 32 by 32, came once and was recorded as a hash |

Release 0.4.0, the `full` build from its tarball, was run on 2026-12-04 (UTC) on two more desktops, both
virtual machines with no GPU:

| Desktop | What was run |
|---|---|
| GNOME Shell 50.1 (Ubuntu 26.04.1, PipeWire 1.6.2, xdg-desktop-portal 1.21.1, libei 1.5.0) | `check --wake-portal`. `capture observe --route portal --persist permanent --restore-token`, twice: Through the dialog, `Start` was answered after a person's 26 seconds and returned a token; with the token, after 63.9 ms, read as no dialog, and the finding `PORTAL-010` was raised. One stream, with 1 and 2 memory buffers of a still screen. `eis probe`: The connection held, with one seat and three devices, all resumed |
| KDE Plasma, KWin 6.8.2 (Manjaro, PipeWire 1.6.11, xdg-desktop-portal 1.22.1, libei 1.6.0) | The same. Through the dialog, `Start` was answered after 34 seconds; with the token, after 261.6 ms, read as no dialog, and `PORTAL-010` was raised. One stream, with 18 and 9 buffers, all DMA-BUFs with the modifier 0x0. `eis probe`: The connection held, with one seat and three devices, all resumed |

Both desktops announced their libei devices at version 2 of `ei_device`, so neither run sent the `ready`
request; see the list below.

The `full` build of the development tree after 0.4.2, at the commits named, was run on 2026-12-04 (UTC)
on two more desktops, virtual machines on virtio-gl, to try `--buffers dmabuf` and the processor times in
`machine_state`. Each run of every row but the last was `capture probe --route ext-image-copy` for 5
seconds with `--machine-every 1s`, once of the whole output and once with `--window dsisee-input-witness`
beside a still witness window, once with `--buffers shm` and once with `--buffers dmabuf`; the last row
says what it ran:

| Desktop | What was run |
|---|---|
| cosmic-comp 1.0.0 (Pop!_OS, virtio-gl), at `f4e42b6` | Every DMA-BUF format was offered with the implicit modifier alone, so the buffer was allocated with no modifier (`allocated_with` `implicit`), in Abgr8888, the format the shared-memory route takes; the compositor took it. Whole output: 374 frames with shared memory and 5,420 with a DMA-BUF, none failed, every frame with full damage in both. Window alone: 2,210 and 498 frames, full damage. `presentation_time` on the compositor's monotonic clock. The process at the Wayland socket was `cosmic-comp`, whose processor time over each 5 second capture was 2.16 s (shared memory) and 1.57 s (DMA-BUF); steal 0.14 % |
| cosmic-comp 1.0.0 (Pop!_OS, virtio-gl), at `2364197`, which declares a buffer damaged only for its first frame | A still screen. Whole output: 370 frames with shared memory, all with full damage, at 74.9 a second; 15,043 with a DMA-BUF, of which 15,042 came with no damage event. Window alone: 64,926 frames with shared memory and 7,596 with a DMA-BUF, all but 2 of each with no damage. Every frame with no damage carried a `presentation_time` read from the wall clock (`tv_sec` about 1.796e9), and every frame with damage one on the monotonic clock, 72 to 96 seconds since boot. Such times have been left out of every figure since, and raise `CAP-015` |
| labwc 0.20.3, wlroots 0.20.2 (CachyOS), at `740ed34` | No format was offered both in shared memory (Xbgr8888) and as a DMA-BUF (XR24, AR24), so the DMA-BUF was made in Xrgb8888 and the record says its channels are in another order. libgbm chose the linear modifier among the linear and the implicit one, and the compositor took the buffer. On a still screen one frame came in 5 seconds with each kind of buffer, with full damage. The process at the Wayland socket was `labwc`, with 0 or 1 tick of processor time over 5 seconds |
| labwc 0.20.3 (CachyOS), virtio-gpu with virgl, a 0.4.2 build of the development tree | `capture probe --route ext-image-copy --window dsido-screen-animate --read-markers` beside `dsido screen animate` at 30 frames a second. With `--buffers dmabuf` (Xrgb8888, 640 by 360, the linear modifier, 921,600 bytes) all 151 buffers were read through the helper crate's `mmap` and no marker was found in any; with `--buffers shm`, 121 of 121 were decoded. The reason first supposed, that virgl renders into the host's memory where a raw `mmap` of the guest's DMA-BUF does not see it, was not borne out by the run in the next row |
| labwc 0.20.3 and cosmic-comp 1.0.0, virtio-gpu with virgl, the development tree at `63fc377`, the same day | The same pair of commands, with the DMA-BUF read through libgbm's own mapping (`read_path` `libgbm map (gbm_bo_map), read-only`, `map_stride` 2560). labwc: 121 buffers (Xrgb8888, the linear modifier), no marker found in any; with `--buffers shm`, 122 of 122 decoded. cosmic-comp: 8,174 buffers (Abgr8888, the implicit modifier, the same format as its shared-memory buffer), no marker found in any; with `--buffers shm`, 22,522 of 22,522 decoded. So the rows the instrument reads from a DMA-BUF on virgl hold no marker through either mapping, and since the format was the shared-memory buffer's on cosmic-comp, the order of the channels is not why. What they hold is not recorded, since no pixel is kept. `--no-dmabuf-map` read nothing, as meant |

The same labwc machine on a virtio display with no 3D, the same day: An earlier build refused the DMA-BUF
for want of a format offered both ways, which `740ed34` changed. With `740ed34`, libgbm allocated nothing:
The kernel answered `Permission denied` on the render node, which a device with no 3D driver gives for
the dumb buffer Mesa falls back to. The capture records it as `buffer_not_made` at the step `allocation`.
`--buffers dmabuf` with `--route wlr-screencopy` was refused, as it is meant to be.

A build of the development tree after 0.4.2 that recorded the processor times, from before the
compositor's process was found through the instrument's own connection, was run on 2026-12-04 (UTC) on two
more desktops. Each run was `dsisee input witness` for 10 seconds:

| Desktop | What was run |
|---|---|
| GNOME Shell 51.1 (Fedora 45, a virtual machine) | `dsisee input witness --duration 10 --machine-every 2s`. The process the socket named was `gnome-shell`, the compositor itself, which spent 0.25 s of processor time over the run; steal was 0.59 % of the machine's time |
| KDE Plasma 6.8 (KDE neon) | The process the socket named was `kwin_wayland_wrapper`, which made the socket and handed it to `kwin_wayland`. It spent 0 ticks of processor time over the run, while the compositor, `kwin_wayland`, was another process. This is what led to finding the process as the holder of the server end of the instrument's connection |

The build at commit 076d8b6 of the development tree, which looks for the process that holds the server end
of the instrument's own Wayland connection, was run on 2026-12-04 (UTC) on one desktop:

| Desktop | What was run |
|---|---|
| KDE Plasma 6.8 (KDE neon, kernel 7.0.0-44-generic) | `dsisee input witness --duration 10 --machine-every 2s`. The kernel's `unix_diag` was not loaded, so the lookup stood down and the record said why, and the process taken was the one that made the socket, `kwin_wayland_wrapper` (pid 1305), with 0 ticks of processor time over the run, while the compositor, `kwin_wayland`, was its child. This is what led to the lookup of the holder of the listening socket |

The build at commit e6030ed of the development tree was run on 2026-12-05 (UTC) on two more desktops:

| Desktop | What was run |
|---|---|
| KDE Plasma 6.8 (KDE neon, kernel 7.0.0-44-generic) | `dsisee input witness --duration 10 --machine-every 2s`. The kernel's `unix_diag` was not loaded, so the holder of the connection's server end was not looked for, and the process was found as the holder of the listening socket: `/proc/net/unix` had one listening line bound to `wayland-1`, and two processes held it, `kwin_wayland_wrapper` (pid 1305) and its child `kwin_wayland` (pid 1315), so the child was taken (`found_by` `listening_holder`). `kwin_wayland` spent 6 ticks of processor time over 10 seconds, and the wrapper was named beside it as the socket's creator. Steal was 0 ticks |
| cosmic-comp 1.0.0 (Pop!_OS, virtio-gpu with virgl) | `capture probe --route ext-image-copy --window dsido-screen-animate --read-markers` beside `dsido screen animate` at 30 frames a second. With `--buffers dmabuf` (Abgr8888, the implicit modifier, read through libgbm's mapping), 4,136 buffers: No marker in any, and `rows_held` said every one held only zero bytes, every row like the first. With `--buffers shm`, 21,398 of 21,398 decoded. So on virgl the rows the guest reads from such a DMA-BUF are blank: What the compositor wrote did not reach them |

The `full` build for x86_64 (`x86_64-unknown-linux-gnu`) of release 0.6.0, built from commit 10d5c1d of the
development tree, was run on 2026-12-16 (UTC) on three desktops. Each was a virtual machine with virtual
graphics, so no time taken there describes real hardware. Each run was `dsisee check --out`, then `dsitell
health` of its capture, then a closed loop from a remote shell: `dsisee input witness --duration 30 --output
Virtual-1` (a window that fills the machine's one output), `dsido ... inject text hello`, and `dsitell
loop`.

| Desktop | What was run |
|---|---|
| Hyprland (Arch Linux, kernel 7.3.6; the version was not read, since `hyprctl` gave no answer from the remote shell) | `dsisee check`: Session, the compositor, capture, the clipboard and outputs working, and portal, input and audio present; 4 findings, all notices (the compositor's version command gave no answer, the session's type was `tty`, the portal had no RemoteDesktop interface, and `/dev/uinput` was not openable by the user). The closed loop over the wlroots virtual keyboard (`dsido wlr inject text hello`): 10 of 10 steps paired with an event the witness recorded; the time from a step being requested to its event arriving was 0.146 ms at the median and 0.210 ms at the 95th percentile, and the witness had the keyboard focus |
| GNOME Shell 50.1 (Ubuntu 26, kernel 7.0.0-44-generic) | `dsisee check`: Session, the compositor and outputs working, and portal, capture, input, clipboard and audio present; 3 findings (the session's type was `tty`, `/dev/uinput` was not openable by the user, and the compositor offers no data-control protocol, which is information). The closed loop on the kernel route (`dsido kernel inject text hello --elevate-with sudo`): 10 of 10 steps paired; 0.171 ms at the median and 0.322 ms at the 95th percentile, and the witness had the keyboard focus |
| KDE Plasma, KWin 6.7.4 (Debian, kernel 7.3.5) | `dsisee check`: Session, the compositor, the clipboard and outputs working, and portal, capture, input and audio present; 2 findings (the session's type was `tty`, and a portal backend descriptor was for another desktop, which is information). The closed loop on the kernel route (`dsido kernel inject text hello --elevate-with sudo`): 10 of 10 steps paired; 0.257 ms at the median and 0.365 ms at the 95th percentile, and the witness had the keyboard focus |

These runs read each desktop's state and ran one loop each. They did not capture a screen, read a
stream, or use the options that release 0.6.0 added to `capture observe`.

The builds of release 0.6.1, made from commit 13da47e of the development tree (the released source differs
from it only in documents), were run on 2026-12-28 on four virtual machines. The x86_64 `full` build ran
`dsisee check --out`, `dsitell health` of its capture and the closed loop described above. The 64-bit ARM
machine is fully emulated, so no time taken there says anything of a real one.

| Desktop | What was run |
|---|---|
| Hyprland 0.57.2 (Arch Linux, kernel 7.3.11) | `dsisee check`: 4 findings, all notices or information (the compositor's version command gave no answer, the session's type was `tty`, the portal had not been started, and `/dev/uinput` was not openable by the user). The closed loop over the wlroots virtual keyboard: 10 of 10 steps paired; 0.176 ms at the median and 0.306 ms at the 95th percentile |
| GNOME Shell 50.1 (Ubuntu 26, kernel 7.0.0-56-generic) | `dsisee check`: 3 findings. The closed loop on the kernel route: 10 of 10 steps paired; 0.222 ms at the median and 0.356 ms at the 95th percentile |
| KDE Plasma, KWin 6.8.4 (Fedora 44, kernel 7.3.11) | `dsisee check`: 2 findings. The closed loop on the kernel route: 10 of 10 steps paired; 0.227 ms at the median and 0.390 ms at the 95th percentile |
| GNOME Shell 48.7 (Debian 13, kernel 6.12.118, emulated aarch64) | Both aarch64 builds (`full` and `portable`): `dsisee check --wake-portal`, `dsitell health`, `dsitell bundle`, and a closed loop on the kernel route with a fullscreen witness and a pointer click at the middle of the screen first. Each paired 10 of 10 keys |

On the Hyprland machine, whose session bus is run by dbus-broker 37, another program sent one signal with an
unknown header field to a running `dsisee portal probe --soak 20s`. The `full` build of 0.6.0 stopped
watching after 6 seconds, reported that it had run its length and exited 0. The build of 0.6.1 watched for
the 20 seconds and recorded the name changes that came after the signal. With the same signal without that
field, both ran the 20 seconds.

The builds for 64-bit ARM (aarch64) of release 0.4.0 were run on 2026-12-04 (UTC) on one desktop: GNOME
Shell 48.7 on Debian 13, with PipeWire 1.4.2, on a fully emulated machine, so no time taken there says
anything of a real one.

| Build | What was run |
|---|---|
| `full` (`aarch64-unknown-linux-gnu`) | `dsisee check --wake-portal`: The first run, just after the machine started, was ended by its 30 second limit while the portal was being started, and said so of each dissector it had not reached; the second took 6.5 seconds and examined every function. `dsitell health` and `dsitell bundle` of that capture. `dsisee audio stream --duration 3`: 124 buffers arrived through libpipewire. A closed loop on the kernel route: `dsido kernel inject text hello` with `--elevate-with sudo`, a fullscreen `dsisee input witness`, and `dsitell loop`, which paired 10 of 10 keys. A witness window that was not fullscreen was not given the keyboard focus when started from a remote shell, and `--wait-witness` then sent nothing and said why |
| `portable` (`aarch64-unknown-linux-musl`) | `dsisee check --wake-portal`, `dsitell health` and `dsitell bundle`. No `dsido` command of this build was run |

Nothing has been run on aarch64 hardware.

Not run anywhere:

- `dsido load memory`
- `--step-ms` and `INPUT-013`
- The `ready` request on a libei connection. The client library is `reis` 0.7.1 since 2026-12-03, which
  announces version 3 of `ei_device`, and the instrument answers each device's `done` with `ready` and
  records it as `device_ready_sent`. Every run of `eis probe`, `eis observe` and `dsido eis inject` in
  the tables above was made with `reis` 0.6, which announced version 2 and had no such request, so none of
  them sent it. `eis probe` of release 0.4.0 was run on 2026-12-04 on GNOME Shell 50.1 with libei 1.5.0
  and on KWin 6.8.2 with libei 1.6.0: Both announced their devices at version 2 and resumed them, and the
  request was not sent. So no run on a desktop has sent it. It was run only against the server half of
  the same library, in a test.
  What would confirm it: On a desktop whose compositor is built against libeis 1.6.0 or later and sets
  `EIS_FLAG_DEVICE_READY`, `dsisee eis probe --out probe.json` with the dialog allowed. The capture has
  to hold, for each `device_added` whose `ei_device_version` is 3, a `device_ready_sent` and after it a
  `device_resumed`, and the report `Devices resumed` above zero. A `device_added` at version 2 says the
  compositor does not ask for the request, and such a run confirms only that nothing else broke
- `--layout` of `dsido wlr inject` on any compositor but Sway 1.9, and the reading of a libei keyboard's
  announced keymap (its hash and the name of its symbols)
- `--redact-app-ids` of `dsitell bundle` and `dsitell scrub`, and the replacement of window titles, on a
  capture of a real desktop
- `--from` and `--until` of `dsitell timing --series` on a capture of a real run
- The idle inhibitor on any desktop but KWin 6.8.2 and GNOME Shell 48.7
- The watch of the session through an output switched off. The first watch, which followed the command's own
  session, was also run on an X11 session (systemd 257) on 2026-11-28, beside `dsisee portal probe
  --duration 2`, where nothing changed: It found its session by the process, subscribed, and read it at
  both ends
- `--window` and `--cursor` of the two `capture` commands, on any compositor but cosmic-comp 1.0.0
- `--output` of `dsido screen animate`, and `dsisee observe` on a machine with more than one output.
  `--output` of `dsisee input witness` was run on 2026-12-16, on three machines that each had one output
- `--wake-services` succeeding in starting a service
- `dsido output set` through Mutter's DisplayConfig on GNOME 51, and through KWin's
  kde_output_management_v2 on KWin 6.5.6
- `--session remote-desktop` on the capture commands
- A service that exports `org.freedesktop.RemoteDesktop1`
- The output order from `kde_output_order_v1`
- `--memory-buffers` of the two `capture` commands, and `--modifiers` with `all` or with a list other
  than `linear`
- On the portal route, the reading of a marker from a DMA-BUF of any graphics driver but the one in the
  table above, and from a DMA-BUF whose modifier is not the linear one, which that route never reads as
  pixels
- `--no-dmabuf-map`
- Of `--buffers dmabuf`: A marker read through libgbm's own mapping on any driver but virgl, where it
  was run and found none, the rows reading as all zero bytes (above); a mapping libgbm refused; the hash of a cursor's image through it (`--cursor`); `CAP-014`; the render node found through
  a primary node's sibling; and any desktop but cosmic-comp 1.0.0 and labwc 0.20.3
- `--cursor-mode metadata` on any desktop but KWin 6.8.2, the cursor lines of `dsitell timing` for a
  capture taken with it, and `CAP-013`
- The kind of buffer in the records of wlr-screencopy, and the statement of it in `dsitell health`
- The processor times in `machine_state` on any desktop but cosmic-comp 1.0.0, labwc 0.20.3, GNOME Shell
  51.1 and KDE Plasma 6.8, and the lines of the soak report that rest on them
- The search for the process that holds the server end of the instrument's Wayland connection
  (`connection_peer`, and `found_by` `connection_peer`), on any desktop and on any kernel: The request to
  the kernel's socket diagnostics has not been answered by a kernel, since `unix_diag` was loaded on none
  of the machines it could be tried on, and the instrument does not load it. On the KDE run of the build
  at 076d8b6 above it stood down for that reason
- The lookup of the process that holds the listening Wayland socket (`listening_socket`, and `found_by`
  `listening_holder`), on any desktop but KDE Plasma 6.8 (above)

Not recorded either way. A run in the tables above may have used one of these, and the record of that
run does not say so, so each is listed neither as run nor as not run:

- Which commands took `--soak` in the long runs. The record names the desktop and the route of each and
  no command
- `dsido load cpu`. One of the long runs on Sway 1.9 was made with four processors loaded, and the record
  does not name what loaded them
- `dsitell timing --series` and its `--exclude-locked` on a capture of a real run. The record gives
  figures of the long runs minute by minute, and the stalls of one with its locked span left out, and
  does not name the command that gave them
- `--until-file` of `dsisee capture observe`, and `--animation` of `dsitell timing --series` and of
  `dsitell health`. The paired long run on Sway 1.9 ended with its animation, and the record does not
  say by which of the two
- `--wait-focus` of `dsisee input witness`, with its request to be activated and its note of the
  keyboard focus, and `--wait-witness` of the three `inject` commands with a witness that had the focus.
  The run on KWin 6.8.2 was made "with the focus wait", which may be either. On aarch64 `--wait-witness`
  was run with a witness that had no focus, and sent nothing
- `--modifiers linear`. On KWin 6.7.4 the stream was offered both layouts and the linear one alone, and
  the record does not name the option
- Of what was changed for touch after the runs of 2026-11-28: The `settle` and `touch_wait` records,
  `--settle-ms` of `dsido eis inject`, the wait on the kernel route, the seat in the witness's note, and
  the end of the injection capture that `dsitell loop` holds an event to. The runs of 2026-11-29 were
  made after those changes, and their record says what was delivered and when the seat had touch on the
  libei route, and nothing of these

## The three tools

One package builds three programs, and with the `kernel` feature a fourth, small one. They are separate
because of what each is allowed to do.

| Program | What it does | What it may do |
|---|---|---|
| `dsisee` | Watches | Reads and records. It has no command that injects input or changes a setting, so it is safe to run on any machine, including one being diagnosed for a bug report. |
| `dsido` | Drives | Changes the machine. It injects input into the live desktop over three routes, enables an input capture session, replaces what the clipboard holds, changes an output's mode or scale and puts it back, presents marked frames on the screen at a rate of its own, and plays a marked sound into a sink. Every command writes a capture of what it did. |
| `dsitell` | Interprets | Reads capture files and says something about them: Health, findings, timing, the loops that pair two or three captures, what differs between two, a matrix of several, a capture read again, the redacted bundle and the publishable set. It connects to no bus, no compositor and no PipeWire, and needs no graphical session. |

`dsido-uinput` is the helper `dsido kernel inject` starts. It is the only program here that opens
`/dev/uinput`, and so the only one that may need more rights than the user has. It takes no arguments, reads
one bounded request, and is described under [dsido commands](#dsido-commands).

Every tool has the same three help surfaces:

```bash
dsisee --help                  # flags, and the command table
dsisee help                    # every command, grouped, with its syntax
dsisee help portal diagnose    # one command in full: arguments, examples, notes, needs and gates
dsisee help portal             # the commands of one group
```

The detailed help for a command states three gates: Whether it shows a permission dialog, whether it needs
privilege, and whether it has side effects. The listings tag a gated command with `[dialog]`, `[privileged]`
or `[side effects]`.

## dsisee commands

| Command | What it does |
|---|---|
| `portal diagnose` | Records whether the portal is on the session bus and who owns it, every interface it exports with its version, the backends found (from bus names and from `.portal` files, each marked with its source), and the properties of RemoteDesktop, ScreenCast and InputCapture, with the bits of the four that are bitmasks (the available source types, cursor modes and device types, and the supported capabilities) named beside the number. A portal that is not running is reported as that, with a note that it is normally started on demand; `--wake-portal` (or `--wake-services`, the same flag under the name that covers every service started on demand) has the command start it through D-Bus, and the capture and the output then say that the instrument woke it, under which flag, and how long that took. No dialog. |
| `portal probe` | Records the same, then watches portal and compositor bus names change owner for a set time, which shows a portal or backend restarting. With `--soak <duration>` the watch is a long run written to `--out` as it goes. |
| `pipewire diagnose` | Runs `pw-dump` and records every object verbatim, plus the daemon's version as the core object reports it. Lists the nodes. |
| `pipewire probe` | Runs `pw-profiler` for a set time, records every object it prints with the daemon's own timestamps, and summarizes the driver's cycle intervals as a distribution, with gaps. Needs a running graph. |
| `wayland diagnose` | Records the compositor's identity: The session variables, the process that owns the Wayland socket, and the version from the compositor's own programs, each with its source. |
| `wayland protocols` | Reads the Wayland registry in-process and records every global as advertised. Then sorts them by a built-in table, which is marked as an interpretation. |
| `session logind` | Reads each login session's state from systemd-logind and records it as a snapshot. |
| `session remote-desktop` | Reads what the session bus shows of `org.freedesktop.RemoteDesktop1`, the draft common interface for remote desktop servers: Whether its name has an owner, each interface the service's objects export with every member as the service's own introspection declares it, the properties as read, and the session files' `X-RemoteDesktop1-Supported` key. Calls no method of the interface and starts nothing. The summary compares what is exported with the draft as it was read on 2026-11-27, and says so. See [The draft remote desktop server interface](#the-draft-remote-desktop-server-interface). |
| `eis diagnose` | Records what of libei is installed (development package and runtime library, kept apart) and the compositor's identity, then prints a support level that is assumed from a built-in table and labeled as such. Nothing is tested. |
| `eis probe` | Opens a libei connection through the RemoteDesktop portal, keeps it for a set time, and reports its life from the records: Each step of opening it, how long the dialog took to be answered, the devices, and if it closed, how many milliseconds after the handshake and after the last device event. It names no cause. Shows a permission dialog. Sends no input. A device announced at version 3 or later of `ei_device` is sent the `ready` request the protocol asks of a client, which is recorded as `device_ready_sent`, and the report says for how many it was sent. |
| `eis observe` | Opens the same connection and records every libei event, and each step of opening it, and the `ready` it sends for a device at version 3 or later of `ei_device` (`device_ready_sent`). Shows a permission dialog. Sends no input. With `--persist` and `--restore-token <file>`, here and for `eis probe`, the session asks for a restore token and sends the one the file holds, as the portal route of `capture observe` does. |
| `input routes` | Says which input routes this desktop advertises, in both directions, from four dissectors: The uinput node and the kernel's device list, the registry (the two wlroots virtual device managers), the portal (RemoteDesktop and InputCapture) and what of libei is installed. It prints the input part of the health summary of that capture. Sends and captures nothing. |
| `input witness` | Opens one window and records every keyboard, pointer and touch event the compositor delivers to it, each with the event's own time and the instrument's arrival time, and the frame it commits in answer. The watching half of the closed loop. Injects nothing. `input` feature. With `--markers` the frame it commits in answer carries a screen marker that encodes the commit's number, which a capture taken with `--read-markers` reads back. With `--soak <duration>` it is a long run: See [Long runs and load](#long-runs-and-load). `--output <name>` makes the window fill the output of that name. |
| `input capture` | Opens an InputCapture portal session and records what the portal reports: The version, the capabilities supported and granted, the zones, and its answer to a barrier on each edge of every zone. The session is not enabled, so nothing is captured. Shows a permission dialog. `eis` feature. |
| `capture probe` | Picks the capture route, says which one it took and why, captures frames and summarizes the records: Request-to-ready time and the interval between ready events as distributions, gaps in that interval, and damage. The route is the Wayland capture protocol the compositor advertises, ext-image-copy-capture-v1 or wlr-screencopy. `--output` picks the output by name, and `--route` the route. Through the ScreenCast portal (`--route portal` or `--allow-dialogs`, which show a dialog) a build with the `pipewire` feature times the stream's buffers instead: The interval between them by arrival and by the producer's `pts`, gaps, damage, and the share of DMA-BUF and memory buffers. A build without the feature exits 1 there and says why, before any dialog. With `--read-markers` it reads each buffer's pixels, looks for a screen marker and records the counter it decoded, where it found it and a confidence, and never a pixel, and of a buffer in which it decoded none, figures of what its rows held from which no image can be rebuilt; a buffer whose memory it could not read is recorded as not read, with the reason. A DMA-BUF of the portal route that the PipeWire client library did not map is read through the helper crate, which maps it read-only and copies its rows between two `DMA_BUF_IOCTL_SYNC` calls, when the stream's format is fixed on the linear modifier; `--no-dmabuf-map` turns that off. `--memory-buffers` asks the portal route for buffers in shared memory. `--modifiers <auto|linear|all|LIST>` says which DRM format modifiers the portal route offers with its DMA-BUF formats: The default, `auto`, is the implicit and the linear one, as before; `all` reads the formats the stream's node lists first and offers back every modifier it lists; a list offers exactly those. The summary says what was offered, what the node lists, which modifier was chosen, and whether a second Format arrived when it was fixed. `--buffers <shm\|dmabuf>` says what the instrument copies frames into on ext-image-copy-capture-v1, as for `capture observe`, and the summary's buffer line names the kind and, for a DMA-BUF, its modifier. |
| `capture observe` | Picks the route the same way, runs the capture and records every session and frame event and every request the instrument made, with the compositor's clock and the instrument's clock kept apart. Through the portal route (`--route portal`, or `--allow-dialogs` where no Wayland protocol is advertised) it opens a ScreenCast session, which shows the dialog in which a person chooses what is shared, and records each step with its length, what was asked for, and each stream the portal answered with. A build with the `pipewire` feature then reads the stream up to `--frames` buffers or `--duration`: The formats it offered, the formats the node enumerates, the format chosen, each change of state, and each buffer with both of its times, its data blocks and its metadata. The report and the JSON `summary` then say what was negotiated as plain fields: The pixel format, its DRM code and the modifier it was fixed on, the kind of the buffers, every data type seen,, the data blocks and planes of a buffer, and each way the blocks were laid out with its chunk offsets and strides, which shows a multi-plane stream at a glance. A build without the feature records the stream as not read. `--source-types` and `--cursor-mode` choose what is asked for (default: A monitor, with the cursor embedded). With `--cursor-mode metadata` the cursor comes beside the frames, and what the buffers say of it is measured: How many carried a cursor block, how often the position and the image changed, and the interval between position updates; of the image a capture holds its size, hotspot, length and SHA-256, never the image. `--session remote-desktop` opens the one RemoteDesktop session with devices and sources that a remote desktop server opens, in the place of a ScreenCast session. With `virtual` among the source types the desktop is asked for a virtual monitor, and a second Wayland client watches the `wl_output` globals from before the session is created until after it is closed, so the capture holds whether an output appeared, how long after `Start` was answered, and whether it was gone once the session was closed. No restore token is used unless `--persist` and `--restore-token <file>` ask for one: The session then asks the portal to keep the permission, a token the file holds is sent, and the token `Start` answers with is written to the file, mode 0600. A capture holds a token's length and SHA-256 and never its text. With `--read-markers` it reads each buffer's pixels, looks for a screen marker and records the counter it decoded, where it found it and a confidence, and never a pixel, and of a buffer in which it decoded none, figures of what its rows held from which no image can be rebuilt; a buffer whose memory it could not read is recorded as not read, with the reason. On the portal route a linear DMA-BUF the client library did not map is read through the helper crate, and `--no-dmabuf-map` turns that off, as for `capture probe`. `--memory-buffers` asks the portal route for buffers in shared memory. `--modifiers <auto|linear|all|LIST>` says which DRM format modifiers the portal route offers with its DMA-BUF formats, as for `capture probe`; with `all`, a node that lists no modifier is read again once, 100 ms later, in case its producer published its DMA-BUF formats just after it made the node, and a node that still lists none is said to, in the report and in `dsitell health`, where the run would otherwise look like one that asked for memory; what was offered, each modifier the node lists and whether each Format had its modifier fixed are in the records. A modifier the instrument could not import is still a valid observation, since no buffer is mapped unless `--read-markers` asks for it. With `--soak <duration>`, on the two Wayland capture protocols, it is a long run written to `--out` as it goes: See [Long runs and load](#long-runs-and-load). Through ext-image-copy-capture, `--window [<app-id\|title\|identifier>]` captures a window in the place of an output (with no value, the window of `dsido screen animate`), after recording every toplevel the compositor lists with its title, app id and identifier, and `--cursor` also captures the cursor's own session over the source: Its position, hotspot, enter and leave events and the frames of its image, as a stream of its own. `--buffers <shm\|dmabuf>` applies to ext-image-copy-capture-v1 only, and says what the instrument makes for the frames to be copied into: Shared memory by default, or with `dmabuf` a DMA-BUF. That is allocated through libgbm on the render node whose device number the session names (found by `stat` on the nodes under `/dev/dri`, and through sysfs from a primary node to the render node of the same device), in the format the shared-memory buffer would have when the session offers it as a DMA-BUF too, with every modifier the session offered for it, and handed over through `zwp_linux_dmabuf_v1`. The buffer's record names the device, the node, the format's DRM code, the modifier libgbm chose by its number, and each plane's offset and stride. A buffer that cannot be made (no render node, no format offered both ways, libgbm refused, the compositor refused) is a `buffer_not_made` record with the step and the fault, and the command ends as not available, refused or failed by the fault's kind: It never falls back to shared memory. With `--read-markers` such a DMA-BUF is read through libgbm's own read-only mapping (`gbm_bo_map`), whatever modifier libgbm chose, since the mapping gives linear rows of any buffer it made; each reading names that path and the stride the mapping gave, a mapping libgbm refused is recorded as not read with libgbm's words, and `--no-dmabuf-map` turns the reading off. The cursor's session takes the same kind, and its image is hashed through the same mapping. wlr-screencopy stays on shared memory, and the portal route's buffers are the producer's, so the option is refused on both. A build without the `dmabuf` feature takes the option and ends as not available when it is `dmabuf`. With `--quiet-reference <seconds>`, the command first holds still for that long with nothing capturing and reads the compositor's processor time at both ends of the wait, and the report gives the compositor's milliseconds for each captured frame: The run's ticks less the quiet window's rate over the run's time, over the frames delivered, with the run's ticks alone beside it; it is refused with `--soak`. `--pixel-formats <LIST>` names the pixel formats the portal route accepts, the one preferred first (`RGBx,BGRx`), from the eight 8-bit RGB formats by SPA's names: Each is offered as a DMA-BUF format and again as a memory format in that order, so a sender that gives a consumer its preferred format when both are on offer can be tried with a consumer that prefers another; the default is the order before the option, `BGRx,BGRA,RGBx,RGBA`. `--hold-buffers <N|all>` with `--hold-for <duration>` (default 2s) makes the portal route's consumer keep the first N buffers its sender gives, or all of them, and give none back until the time has gone by from the first: Each held buffer is described and recorded as any other, and the release is a `buffers_released` record, which `dsitell health` and `dsitell timing` read as how many were held and for how long nothing came meanwhile, since a sender that is short of buffers because its consumer holds them all may stop sending. Hold mode leaks one PipeWire stream object per run, and no other mode does: The crate forbids unsafe code, and the library's buffer guard returns its buffer when it is dropped, so a buffer can be kept past the event that dequeued it only by keeping the stream it borrows for good; the stream is disconnected when the read ends and the process ends with the command. The read lasts until the buffers are given back, and the flags are refused with `--soak`. |
| `clipboard routes` | Says which routes to the clipboard this desktop offers, from the registry (the two data-control managers), the portal (Clipboard and RemoteDesktop) and, with the `clipboard` feature, the two data-control dissectors, which record what the selections offer. It prints the clipboard part of the health summary of that capture. No dialog, no content read, nothing set. |
| `clipboard observe` | Picks the clipboard route, says which and why, and records the selections through it: Each offer and its mime types, which offer is the selection and which the primary selection, and their changes for `--duration`. The offers and selections that were already there when it bound are marked `initial`, apart from the changes it watched. With `--read` it reads each selection's content as one mime type and records its length, its SHA-256 and when it was asked for, when its first byte came and when it ended. A read waits for the content on every route: The pipe the portal's `SelectionRead` hands out is waited on until it can be read, and one that never becomes readable within `--read-timeout` ends as `timed_out` and not as `failed`. The content is never stored unless `--keep-content` says how many bytes. The route is ext-data-control-v1 or wlr-data-control where the compositor advertises one, and the portal's Clipboard interface on a RemoteDesktop session where it advertises neither (`--route portal` or `--allow-dialogs`, which show a dialog; needs the `eis` feature too). Through the portal each `SelectionOwnerChanged` signal is recorded as sent, every option with its D-Bus signature, and its mime types are read from an array of strings or from a structure that holds one, which is how GNOME Shell 48.7 sends them; a selection is called cleared only when the signal names no mime type. `clipboard` feature. |
| `output observe` | Records every output through each interface that describes it and prints them side by side, then the outputs part of the health summary: wl_output with xdg-output, wlr-output-management and KWin's kde_output_device_v2 (`outputs` feature), and in every build Mutter's `GetCurrentState` and KScreen's `getConfig` on the session bus, each answer raw, each only when its bus name has an owner. With `--duration` it goes on recording wl_output events, so that a change made meanwhile is in the capture. `--output <name>` describes only the output of that name; every output is recorded either way. Changes nothing. |
| `audio observe` | Runs the PipeWire graph dissector and the profiler, and prints the audio part of what they recorded: Sinks, sources, the streams that play and record, the links between them, the default sink and source, each node's state and negotiated format, the profiler's xrun count, and the audio part of the health summary. Plays nothing and records no sound. |
| `audio stream` | Listens on a sink's monitor for `--duration` seconds, the default sink unless `--node` names one, and records the stream: The format it offered (32-bit float, 48 kHz, one channel) and the format settled on, as SPA's numbers with their names; each format every sink enumerates; each change of state; the link the session manager made, which says which sink it is; and every buffer, with when it arrived on the instrument's clock, the stream's own time report (`pw_time`: now, rate, ticks, delay, queued, buffered and two buffer counts) and how many frames it carried. No sound is stored: The samples pass through the detector of the marker `dsido audio play` plays and are let go, and each marker found is a record with its frame, its score and a time worked out from its buffer's arrival, uncertain by one buffer period at worst, which the record says. `--expect <count>` makes hearing fewer markers a failure. In a build without the `pipewire` feature the command is there and ends as not available, naming the feature. Plays nothing and changes no setting. |
| `observe` | Reads which transports the session has, runs every dissector that shows no dialog, needs no privilege and has no side effects, lists the ones it skipped and why, and emits one capture with all the records. The two capture protocols take three frames of every output the compositor advertises, one output after the other, and with more than one the health summary, `dsitell timing` and `dsitell matrix` give each output's frames beside the frames of all. `--allow-dialogs` also runs the three dissectors that show a dialog, the screen cast session, the libei connection and the portal clipboard session, one after the other. `--wake-portal` lets the portal dissector start a portal that is not running, which the capture records. `--wake-services` does that and also lets a display configuration dissector start its desktop's service when it is not running, recorded the same way. |
| `check` | Takes the capture `observe` takes, then prints the health summary `dsitell health` gives of it. A convenience that calls the same code and adds no verdict of its own. Read-only, and no dialog unless `--allow-dialogs` is given. |
| `help` | Command help. |

Every one of these commands takes a capture. `--out <file>`, on any of them, also writes the capture to a
file as JSON; `--json` prints the same document on standard output. The text a command prints without
`--json` is a summary for a person and is not something `dsitell` can read.

The capture is written whole when the command ends, which with `--duration` is after the time asked for.
Until then the file `--out` names is not there, and a file a shell made for the output of `--json` is
empty. Only a run with `--soak` writes its capture as it goes. `dsitell` says which of these is the case
of a file it is given too early: That there is no such file, that it is empty, or that its JSON ends
before the document does.

`eis probe` and `eis observe` are compiled with the `eis` feature, `capture probe` and `capture observe`
with the `capture` feature, and `clipboard observe` with the `clipboard` feature. A command that a build
was compiled without does not appear in that build's help.

### The dissectors

`observe` runs these, in this order. Each of the single-purpose commands above is the front of one or two of
them.

| Dissector | Runs when | What it records |
|---|---|---|
| `compositor-identity` | always | `XDG_CURRENT_DESKTOP`, `XDG_SESSION_TYPE`, `WAYLAND_DISPLAY`; the process on the Wayland socket; each version command tried, with its raw output |
| `libei-install` | always | For libei and libeis: The development package version from `pkg-config`, and each runtime library file found by name |
| `kernel-input` | always | `/dev/uinput` (whether it exists, its owner and mode; read with `stat`, never opened), who the instrument runs as, and each device of `/proc/bus/input/devices` with whether it is virtual |
| `logind` | system bus | Each login session's state |
| `remote-desktop-interface` | session bus | The draft interface `org.freedesktop.RemoteDesktop1`: Name ownership, each exported interface with its members, properties, and the session files' key |
| `wayland-registry` | Wayland socket | One record per global: Name, interface, version |
| `portal` | session bus | Frontend owner, exported interfaces and versions, backends by source, properties of the three session interfaces, and name-owner changes when given a duration |
| `pipewire-graph` | `pw-dump` on `PATH` | One record per object, verbatim, and the daemon's version |
| `pipewire-profiler` | `pw-profiler` on `PATH` | One record per profiler object, with its native timestamps (2 seconds under `observe`) |
| `ext-image-copy` | Wayland socket, `capture` feature | Every capture session and frame event |
| `wlr-screencopy` | Wayland socket, `capture` feature | Every frame's buffer description, flags, damage and ready or failed event, and every request the instrument made |
| `ext-data-control` | Wayland socket, `clipboard` feature | The seat's selection and primary selection as ext-data-control-v1 sends them: Each offer and its mime types. No content |
| `wlr-data-control` | Wayland socket, `clipboard` feature | The same through wlr-data-control. A compositor offers one, both or neither, and the one it does not advertise is listed as not available |
| `wayland-outputs` | Wayland socket, `outputs` feature | Every `wl_output` event of every output, and the `xdg_output` events where the compositor offers them |
| `wlr-output-management` | Wayland socket, `outputs` feature | Every head and mode event up to the manager's `done`, with its serial. It creates no configuration |
| `kde-output-device` | Wayland socket, `outputs` feature | Every event of every `kde_output_device_v2` object, which is how KWin describes each output: Position, modes and the current one, scale, transform, name, serial number, EDID, capabilities and the settings beside them. It comes by the objects whichever way the compositor offers: One `kde_output_device_v2` global for each output (KWin on Plasma 6.5.6), or `kde_output_device_registry_v2`, which hands out a device for each output (KWin 6.8.2), and each `global_bound` record names the interface. It also records the output order from `kde_output_order_v1`. It binds and listens and sends no request, and never binds `kde_output_management_v2`. The device protocol is version 26, from the definition in `protocols/` |
| `mutter-display-config` | session bus | The answer of `org.gnome.Mutter.DisplayConfig.GetCurrentState`, raw, when the name has an owner; otherwise whether D-Bus can start it, and not available |
| `kscreen` | session bus | The answer of `org.kde.kscreen.Backend.getConfig`, raw, with its reply's signature, when `org.kde.KScreen` has an owner; otherwise whether D-Bus can start it, and not available. On the KWin sessions looked at (Plasma 6.5.6 and 6.8.2) the name had no owner, and on 6.8.2 D-Bus could not start it either: KWin describes its outputs through `kde_output_device_v2` |
| `portal-screencast` | session bus, `capture` feature, `--allow-dialogs` | Each step of opening a ScreenCast portal session, what was asked for, each stream the portal answered with, and the stream itself: Read for three buffers or two seconds with the `pipewire` feature, recorded as not read without it |
| `eis` | session bus, `eis` feature, `--allow-dialogs` | Each step of opening the libei connection, and every libei event |
| `portal-clipboard` | session bus, `clipboard` and `eis` features, `--allow-dialogs` | Each step of opening a RemoteDesktop session with the clipboard asked for, the interface versions, and whether the portal's answer says the clipboard is enabled |

Three more dissectors are each the back of one command and are not run by `observe`: `input-witness` (`input
witness`), which needs a window to be open for a while, and `input-capture` (`input capture`), which shows a
dialog of its own. The injectors of `dsido` are listed in their captures the same way, as `inject-eis`,
`inject-wlr` and `inject-kernel`, and its clipboard and output drivers as `set-ext-data-control`,
`set-wlr-data-control`, `set-portal-clipboard` and `set-wlr-output`.

How each compositor's version is obtained:

| Compositor | Process name | Asks the running compositor | Answers for the installed program |
|---|---|---|---|
| GNOME (Mutter) | `gnome-shell` | | `gnome-shell --version` |
| KDE (KWin) | `kwin_wayland`, or its wrapper | | `kwin_wayland --version` |
| Sway | `sway` | `swaymsg -t get_version` | `sway --version` |
| Hyprland | `Hyprland` | `hyprctl version -j` | `Hyprland --version` |
| niri | `niri` | `niri msg version` | `niri --version` |
| Wayfire | `wayfire` | | `wayfire --version` |
| COSMIC | `cosmic-comp` | | `cosmic-comp --version` |
| labwc | `labwc` | | `labwc --version` |

The process is the one the kernel names for the Wayland socket (`SO_PEERCRED`). When no process was
identified, `XDG_CURRENT_DESKTOP` selects the commands and the record says so. The raw output is recorded
whole. `swaymsg -t get_version` and `hyprctl version -j` answer with a JSON document, and the record also
holds the members of it that state the version (`human_readable`, `major`, `minor` and `patch` from sway,
`version` and `tag` from Hyprland). `dsitell` names the version by those members, and for a command that
prints text by the line that states the version, whole: No number is cut out of a line of text. Any other
compositor gets no version.

### The draft remote desktop server interface

`org.freedesktop.RemoteDesktop1` is a common D-Bus interface between a desktop and a remote desktop server
that was proposed in June 2026. It is an open draft, not merged: The specification is
<https://gitlab.freedesktop.org/xdg/xdg-specs/-/merge_requests/115>, and what exists of it in desktops are a
merge request for Mutter and prototypes for KDE and wlroots. `docs/reference/remote-desktop-interface.md`
lists each source with its address and revision, all read on 2026-11-27, and what they say.

The draft's text and its implementations disagree on the bus name, and the draft and Mutter's copy of the
interface disagree on members. So `dsisee session remote-desktop`, and the `remote-desktop-interface`
dissector `observe` runs, take nothing from a table: Both names are looked up, and what a service exports is
read from the service's own introspection document and its properties. The dissector reads and nothing
else. It calls no method of the interface, since `CreateSession` creates a remote desktop session and may
end another, and it never calls a name with no owner, since that would have the bus start a service.

The command's summary then compares what is exported with the draft as it was read, member by member, and
names the draft's address, commit and date with every comparison. A difference says which revision a service
follows. It is no fault of the service and raises no finding.

`dsitell health` has one line for the interface, under "Also looked for": Present, absent or not examined.
It is not examined, and not absent, when neither name has an owner and D-Bus lists one as activatable.
It is not a function and not a route, and it changes no state and raises no finding.

Not examined by anything here: Whether a session can be created, and whether the libei socket and the
PipeWire stream a session hands out work. Those need a driver in `dsido` and a desktop that exports the
interface.

### What these commands do not do

- No command measures libei support except `eis probe`. The level `eis diagnose` prints is assumed from a
  built-in table keyed on the compositor's name (KWin full, no entry otherwise), is labeled "assumed from a
  built-in table" wherever it appears, and has no basis that could be found in this repository's documents.
  The table's Mutter entry is withdrawn and assumes nothing: It said the libei socket closes early, and
  that rested on captures in which this instrument ended the portal session itself. `dsitell health`
  consults the same table for its libei route and prints it with the same label; it gives the state
  `assumed` only when it has nothing else to go on.
- `wayland diagnose` no longer prints a libei version or a support level. Those are in `eis diagnose`.
- The table behind `wayland protocols` ranks nothing and calls nothing missing. It says what each protocol is
  for and which family it belongs to. GNOME and KDE capture through the portal and PipeWire, so a capture
  protocol that is not advertised there is how the desktop works.
- `portal diagnose` does not work out which backend serves which interface, and does not call `ConnectToEIS`.
- A `dsisee` command that only reads never starts the portal unless it is given `--wake-portal` (`portal
  diagnose`, `portal probe`, `observe`, `check`). That flag asks D-Bus to start the portal as a first caller
  would, and records the request with its two stamps between the state as found and the state afterwards.
- The same rule holds for a desktop's display configuration service, which is also started on demand. A
  name with no owner is recorded with whether D-Bus lists it as activatable, and nothing is concluded from
  it about which desktop the session is. On the KWin sessions looked at, `org.kde.KScreen` had no owner,
  and on Plasma 6.8.2 D-Bus did not list it as activatable either: The health summary then says that KWin
  describes outputs through kde_output_device_v2 and that the D-Bus service is not present, and raises
  nothing on it. `--wake-services` (`observe`, `check`, `output observe`, and the two
  `portal` commands) has the instrument start every such service it reads, the portal included, and each
  start is a record of its own that names the flag and has both its times. `--wake-portal` still starts
  the portal and nothing else.
- A command whose job is to call the portal needs no flag and hides nothing: `eis probe`, `eis observe`,
  `capture observe` and `capture probe` on the portal route, the two session dissectors of `observe
  --allow-dialogs`, and `dsido eis inject`. Each looks first whether the portal is running, records what
  it found as `frontend_before`, and when the portal was not running asks D-Bus to start it as a step of
  its own, `activate_portal`, so that the start is not counted inside `connect_portal`. The text output
  says that the command started the portal and how long D-Bus took, and `dsitell health` raises
  `PORTAL-007`. `capture` with `--route auto` still does not ask a portal that is not running.
  `portal probe` watches bus names only and creates no portal session.
- `pipewire diagnose` records formats and modifiers (they are in each object) and does not summarize them.
  Its list of video nodes is a filter on `media.class` and says nothing about a capture running.
  `pipewire probe` does not pick a stream: It summarizes the driver with the most cycles. Its
  `estimated_cycles_per_second` is an estimate from the median interval and is a cycle rate of the graph,
  not a frame rate.
- `capture probe` reports no frame rate of the output. Its `estimated_capture_rate_hz` is an estimate from
  the median interval between ready events, and is the rate the probe's own request loop reached. A gap is an
  interval longer than three times the median; with fewer than two ready frames gaps are not looked for and
  the report says so. `--output` selects by the name `wl_output` gives, so an output advertised below
  version 4 of `wl_output`, which sends no name, cannot be selected by one.
- `eis probe` names no cause when a connection closes. It reports when it closed, measured from the
  handshake and from the last device event.
- `observe` adds no interpretation: No classification and no assumed value. It runs the screen cast and
  libei connection dissectors only with `--allow-dialogs`, and otherwise lists them as skipped.
- `observe` and `check` write the capture even when `--timeout` runs out: What finished is in it, the
  dissector that was running is marked `cut_short_by: command_time_limit` (with its records when it handed
  them back, and as `timed_out` when it did not), those not yet started are listed as `timed_out` with the
  same mark, and the command exits 2. `dsitell health` reads a dissector that handed nothing back as not
  examined, never as a fault of the desktop. The same holds for every command that records for a window,
  and for an interrupt or a termination signal, which exit 130 and 143.
- `observe` and `check` exit 0 once the capture is written, whatever is in it. `check` prints the health
  summary and leaves the exit code alone; `dsitell health` is the command whose exit code follows it.
- GNOME and KDE offer neither ext-image-copy-capture-v1 nor wlr-screencopy. Their route is the ScreenCast
  portal, which shows a permission dialog, so `--route auto` takes it only with `--allow-dialogs`; without
  the flag the two `capture` commands exit 1 there, name both protocols, and name the flag.
- Without the `pipewire` feature no buffer is read through the portal route. The dissector opens the
  ScreenCast session and records it up to the PipeWire remote, and then records each stream as
  `pipewire_stream` with its buffers not read and the reason. So `capture probe` cannot time frames on
  GNOME or KDE in such a build and says so before any dialog is opened, and `dsitell health` reports the
  route as present and not working, with finding `CAP-006`.
- With the `pipewire` feature the stream is read, and no pixel is: The stream is connected without
  `MAP_BUFFERS`, a buffer's description is copied, and the buffer goes straight back to the producer. The
  instrument offers `BGRx`, `BGRA`, `RGBx` and `RGBA`, each first as DMA-BUF and then as memory, so that
  which one the compositor picks is an observation. For DMA-BUF it names only the implicit and the linear
  modifier, having no graphics stack to ask for more; a compositor that hands out only other modifiers
  picks memory here. The pixel formats are the four 8-bit ones, so a 10-bit or HDR cast is not offered.
- The stream client has been built and its tests run against libpipewire 1.4.2. PipeWire 1.6.12 is the
  current upstream release and has not been tried. The tests cover the parameters sent, the records and
  each conversion from libpipewire's structures. A stream has been read on a live desktop, on GNOME
  Shell 48.7 and on KDE Plasma 6.8.2; the table under "What has been run on a real desktop" says which.
- A buffer's `pts` is the producer's own time, and nothing says where its clock starts counting. It is
  never subtracted from the instrument's arrival time.
- A screen that does not change may produce one buffer and no more, since compositors send a buffer when
  the screen changes. `capture probe` then reports few buffers, which is what happened.
- Unless `--persist` or `--restore-token` is given, the portal session is opened with no restore token and
  asks for none, so the dialog is shown every time and its wait is measured apart from the steps the stack
  took. `--output` is refused with the portal route: The person who answers the dialog chooses the source.
- With a restore token sent, the portal may answer `Start` without asking anybody, and when it will not
  take the token it shows the dialog as usual. `Start` succeeds either way and the instrument cannot see
  a dialog, so which happened is judged from how long `Start` took: Under one second is read as no
  dialog. That threshold is an assumption of this tool and not a measurement, and is said to be one
  wherever the judgment is printed (findings `PORTAL-009` and `PORTAL-010`). A `Start` that was not
  answered before `--dialog-timeout`, or was cancelled, is read as a dialog without the threshold. A token
  is used up by being sent, whether or not it was taken, and the next one is the one `Start` answers with.
- `dsitell timing` lists a `Start` with a token as `<session>.open.start_with_token`, apart from
  `<session>.open.start`, and sets the two side by side where the captures hold both; `dsitell compare`
  does the same for a baseline and a candidate, and takes no difference between a `Start` a person
  answered and one the portal answered.
- A virtual monitor is asked for with the source type `virtual`. Whether the desktop made one is not in
  the portal's answer alone, so the capture also holds the `wl_output` globals that came and went while
  the session lived. `CAP-010` is a virtual monitor asked for and none given, and `CAP-011` an output that
  appeared and was still there three seconds after the session's `Close` was answered. Only `wl_output` is
  watched by the capture command; `dsisee output observe --duration`, run beside it, records what
  xdg-output, KWin's devices and Mutter's DisplayConfig say of the same output.
- A stream's properties are recorded as the portal sent them for the six the interface defines (`id`,
  `position`, `size`, `source_type`, `mapping_id`, `pipewire_serial`). A property outside those is not seen,
  because the portal library the toolkit uses does not hand it on.
- The wlr-screencopy dissector copies into a shared-memory buffer only. It records the DMA-BUF format a
  compositor offers and does not capture through it. Its first frame is asked for with `copy` and the
  rest with `copy_with_damage`, so on a screen where nothing changes only the first frame arrives.

## dsido commands

Every `dsido` command changes the machine, and every one writes a capture of what it did (`--json`, `--out
<file>`), which `dsitell` reads like any other.

| Command | What it does |
|---|---|
| `eis inject <action>` | Injects through libei: Opens a RemoteDesktop portal session, takes the libei socket, answers the `done` of each device at version 3 or later of `ei_device` with `ready` (recorded as `device_ready_sent`), waits until a resumed device has each interface the action needs, and sends each step as one libei frame. Before the first step of a touch it gives the touchscreen device `--settle-ms` (default 200), or with `--wait-witness` waits until a witness's seat has touch. Shows a permission dialog, unless a restore token given with `--restore-token <file>` is taken by the portal; `--persist` asks for one. `eis` feature. |
| `wlr inject <action>` | Injects as a Wayland client through `zwp_virtual_keyboard_manager_v1` and `zwlr_virtual_pointer_manager_v1`, which wlroots compositors offer. No dialog. It has no touch: Neither protocol sends one. `input` feature. |
| `kernel inject <action>` | Injects through a uinput device that the `dsido-uinput` helper creates, which for a touch is a touchscreen with multitouch slots. Needs the right to open `/dev/uinput`. `kernel` feature. |
| `eis replay <capture>`, `wlr replay <capture>`, `kernel replay <capture>` | Sends the action an injection capture recorded again, through that route. The capture may come from any route and any machine. Each has the flags and the gates of the route's `inject`, and is in a build with that route's feature. See [Replaying a recorded action](#replaying-a-recorded-action). |
| `input-capture enable` | Opens the InputCapture session `dsisee input capture` opens, then enables it: The pointer is taken when it crosses a barrier, each activation the portal reports is recorded, and the input is given back at once with Release. Shows a permission dialog. `eis` feature. |
| `clipboard set [text]` | Makes marked content the selection through the route the desktop offers, holds it for `--hold` seconds, and records each time a reader asks for it, with when it was asked and when the content had been written. The capture holds the content's length and SHA-256 and never the content. What was on the clipboard is replaced and not put back. `--primary` sets the primary selection, `--size` makes the content large. The portal route shows a permission dialog. `clipboard` feature. |
| `output set` | Changes an output's `--mode`, `--scale` or `--transform` through the interface the desktop has for it, and says which it took and why: wlr-output-management on a wlroots compositor, Mutter's `org.gnome.Mutter.DisplayConfig` on GNOME, `kde_output_management_v2` on KWin (`--route` names one). On each it reads the state, asks the desktop to test the change where the interface has a test, applies it only when the test succeeded, holds it for `--hold` seconds recording every event it causes, and applies the prior state again, also when the apply failed or a time limit or a signal ended the hold or the wait for an answer. On GNOME the test is `ApplyMonitorsConfig` with the method `verify`, the apply uses `temporary` and never `persistent` unless `--persistent` asks, and nothing is sent until the signatures the running service declares have been held against those of Mutter's published interface file. KWin's protocol has no test, so the change is applied untested and the capture says so. A restore the desktop has not answered or confirmed is said in the capture (finding `OUT-004`) and the command exits non-zero. `--test-only` applies nothing. `outputs` feature. |
| `screen animate` | Opens a window that presents a frame at `--rate` frames a second (default 60) for `--duration` seconds, each with a screen marker that encodes the frame's number, and records each commit with the tick it was due at, each frame callback, each presentation feedback, and the ticks it missed itself. `--pattern marker` changes only the marker, `--pattern flash` the whole window. It is what gives a capture probe frames to time on a desktop that sends one only when the screen changes. With `--soak <duration>` it is a long run. `--output <name>` makes the window fill the output of that name, which is how the animation is put on one monitor of several. `input` feature. |
| `audio play` | Plays a short marked sound into a sink, the default sink unless `--node` names one, `--repeat` times, and records each buffer the graph asked for, with when it was asked for and when it was handed back, the frame each marker begins at, and the delay the stream reported for itself at that moment. The marker is a 2047-chip maximum length sequence, 4094 samples at 48 kHz, 85 ms of faint hiss at `--level` dB relative to full scale (default -40): Made to be found to the sample by correlation, at any volume and under other sound. It makes a sound, which is why it is here. In a build without the `pipewire` feature the command is there and ends as not available, naming the feature. See [The audio loop](#the-audio-loop). |
| `load cpu` | Keeps `--workers` threads busy for `--duration` (as 30s or 10m), each counting in a plain loop, and records the machine's state from `/proc` before and after, each worker with both of its stamps and how far it counted, and the processor time the instrument's own process used. It loads the machine it runs on, which is why it is here. No stress tool is called. In every build. See [Long runs and load](#long-runs-and-load). |
| `session inhibit` | Takes the idle inhibitors a long run needs so that the desktop's idle timer does not lock it away, holds them for `--duration` (default 10m), and gives them back: logind's `Inhibit` for `idle` in `block` mode, and `org.freedesktop.ScreenSaver.Inhibit` where a service of the session owns that name and its object declares the call. It records what each answered, logind's own idle action, which idle and power services the session bus had and which program owned each. What a desktop honors is read from what the session then did, never from a table. In every build. |
| `load memory` | Allocates `--mb` megabytes, writes to every page of it, holds it for `--duration`, and records the same. A size larger than `/proc/meminfo` lists as available is refused before anything is allocated. In every build. |
| `help` | Command help. |

### One vocabulary on every route

```
dsido <eis|wlr|kernel> inject key <name>
dsido <eis|wlr|kernel> inject text <text>
dsido <eis|wlr|kernel> inject click [--at x,y] [--button left|right|middle]
dsido <eis|wlr|kernel> inject move --at x,y | --by dx,dy
dsido <eis|wlr|kernel> inject scroll --by dx,dy
dsido <eis|kernel> inject touch tap --at x,y
dsido <eis|kernel> inject touch drag --at x,y --to x,y [--steps n] [--step-ms ms]
```

An action is turned into steps, which are what goes on the wire (a key or a button going down or up, a
motion, a turn of the wheel, a finger going down, moving and coming up), and every route sends the same
steps for the same action. `--at` is a position
inside `--extent` (default 1920,1080). `scroll --by` is in wheel notches; positive is right and down. An
action that is not well formed ends the command with exit code 2 before anything is opened.

Keys are kernel key codes, and a character is turned into the key that produces it on a US layout by one
table that all three routes share (`src/drive/vocabulary.rs`). A character with no key in it is refused:
Left out, and named in the capture with why. What a key then produces is a keymap's decision, and each
route records whose.

`dsido wlr inject --layout <us|gb|de|fr>` uploads that layout's keymap and types a text with the keys the
layout has its characters on, the third level with the right Alt key. The tables are generated, by
`scripts/make-layout-tables.py`, from the xkeyboard-config symbols files as `xkbcomp` compiles them and
from the characters `keysymdef.h` of xorgproto gives the keysyms; `src/drive/layout_tables.rs` states the
versions. A character that is only on a dead key of the layout, as the circumflex on `de`, is refused and
said to be that; no sequence of keys is composed. The other two routes send the keys of a US layout, since
their keymap is the compositor's:

| Route | Whose keymap | What `dsido` does about it |
|---|---|---|
| `wlr` | The one its client uploads. A virtual keyboard has none until then | Uploads the US layout (rules evdev, model pc105, layout us) as an XKB keymap the compositor compiles, and records the text. The keys then produce what the table says whatever the desktop's own layout is. It also sends the modifier state, which a compositor does not work out for a virtual keyboard |
| `eis` | The compositor's. The libei keyboard device announces it as a file descriptor | Records that it was announced, with its format and size, and does not read it. On a layout other than US the text that appears differs |
| `kernel` | The compositor's active layout, applied to the key codes of a kernel device | Records that nothing on this route can read it |

#### Touch

`touch` is one finger on a touchscreen. `tap` puts it down at `--at`, holds it 30 ms and lifts it. `drag`
puts it down at `--at`, moves it to `--to` along a straight line in `--steps` motions (10 unless named, at
most 1000), each a frame of its own with `--step-ms` after it (10 ms unless named, from 1 to 1000, so a
drag is never written in one burst), and lifts it there. Several fingers at once are not in the vocabulary. Every step
carries the touch point's number all the same (`touch_id`, always 0), so the records need no new form when
they are.

| Route | What it has for touch |
|---|---|
| `eis` | libei's `ei_touchscreen`. A touch's position is laid over the device's regions, since the protocol has a touch that goes down outside them discarded: `--extent` is scaled onto the bounding box of the regions, and each step's record holds where it was sent, whether that is inside a region and how it was placed. For a touch, and only then, the portal session selects the touchscreen with the keyboard and the pointer and the seat is asked for the capability; every other action opens the session it always opened, and `dsisee eis probe` is unchanged. The capture holds what `Start` granted beside what was selected. A session that was not granted the touchscreen, or among whose devices none announced the interface in ten seconds, ends as not available and says which. A compositor gives its seat the touch capability a little after the device is resumed, 5.3 ms after the first step was requested on GNOME Shell 48.7, so the device is given `--settle-ms` (default 200) after it starts emulating and before the first touch step, a `settle` record with two stamps of its own; with `--wait-witness` it waits instead until a witness's note says its seat has touch and the witness holds a `wl_touch` (`touch_wait`) |
| `kernel` | A device of its own kind that the helper creates: A touchscreen in the kernel's multitouch protocol B, with ten slots (`ABS_MT_SLOT`, `ABS_MT_TRACKING_ID`, `ABS_MT_POSITION_X`, `ABS_MT_POSITION_Y`), `BTN_TOUCH` and `INPUT_PROP_DIRECT`, and nothing of a keyboard or a pointer. The two position axes go from 0 to the extent less one and have a resolution of 4 units a millimeter, and `device_created` lists every axis with its range and resolution. The device is given `--settle-ms` before the first step and `--settle-after-ms` after the last, and `device_destroyed` holds when its first and last event were written and when it was let go. A `touch_mapping` record holds the range the position axes advertise and each end of the touch with its share of the way across; which output the desktop maps the touchscreen to is recorded as not read, since nothing on this route says. The settle is a `settle` record of its own. With `--wait-witness` the helper holds the first step after the settle until `dsido` gives it the go-ahead, which it does once a witness's note says its seat has touch (`touch_wait`). The exchange with the helper is `dsido-uinput-v4`, and a request of `dsido-uinput-v1`, `-v2` or `-v3` is refused by name |
| `wlr` | None. Its two protocols create a virtual keyboard and a virtual pointer, and neither sends a touch. A touch is refused as not available before anything is opened |

`dsisee input witness` records `wl_touch` where its seat has a touch device: `touch_down`, `touch_motion`
and `touch_up`, each with the id the compositor gave the touch point, and `touch_frame`, `touch_cancel`,
`touch_shape` and `touch_orientation` as they come. A seat has the touch capability only while there is a
touch device, so the witness asks for `wl_touch` each time the seat says it has one and gives the object
back when the seat says it has none: The protocol has a compositor send nothing on an object that was
asked for before the capability last came. Each `seat_capabilities` record says what the seat gained and
lost, and each `seat_device` record what the witness asked for or gave back, and when. Its note under the
runtime directory holds what the seat last said and whether it holds a `wl_touch`, written after the
request for it is flushed, which is what an injector waiting for a witness reads before the first touch
step. The first witness asked once. On Sway 1.9 on 2026-11-28 it saw a tap and nothing of the drag sent right after it, whose
device was a second one.

`dsitell loop` says, for an injection that touches, whether the witness's seat had the touch capability
during the injection and whether the witness held a `wl_touch` then, in so many words when the seat never
had it, when it gained it only after the steps, and when the witness is of the build that kept the first
object. It pairs a touch step with its event by
kind, by order, and by touch point: The injector numbers its points and the compositor gives each contact
an id of its own, so the event a `touch_down` is paired with says which id that point has at the window,
and its motions and its lift are then paired only with events of that id. `dsisee input routes` says, for
each route that is there, what it has for touch, and a touch that had no touchscreen to go through is the
finding `INPUT-012`. A touch the libei route sent to a position in no region of its device is `INPUT-013`.
A replay sends a recorded touch again as it sends any action.

An event is paired with a step only when it arrived before the injection capture ended. A witness often
runs across several commands, and a step whose own event never came would otherwise be paired with the
next command's: Unbounded, the steps of a tap whose events never came would be paired with those of a
drag sent after it, seconds later. The report counts the events that came after the end.

Touch was run on 2026-11-28 on Sway 1.9 and on GNOME Shell 48.7, with the builds of that day, and again
on 2026-11-29 on GNOME Shell 48.7 and on KWin 6.8.2, after the changes those runs led to. The table under
"What has been run on a real desktop" says what each run gave, and the list under it what of the changes
the record of the second runs does not speak of.

### What a capture of an injection holds

The action as asked for, each step as it was sent, and a `keymap` record. A step has the instrument's time
before the request was written (`requested`) and after the write or flush returned (`sent`), and the
protocol's own time where the protocol carries one: The libei frame's timestamp, or the time argument of a
virtual device request. The steps are numbered from zero, which is what `dsitell loop` pairs with the events
of a witness. The capture is written also when the route fell short, with the injector listed as failed,
refused or not available, and the command then still ends as a failure. No command checks that the desktop
acted on what it sent.

### Replaying a recorded action

A capture `dsido <route> inject` wrote holds what was asked for in its `action` record: The word, the key or
text or position, and the extent. `dsido <route> replay <capture>` reads that record and sends the action
again through the route it is called on, which need not be the route the capture came through. The steps of
an action are planned from the action alone, from the table every route shares, so the same action is the
same steps with the same pauses between them: The stimulus is the same, and the response is whatever the
desktop under it gives. That is what comparing two routes, two compositors or two versions needs.

Nothing else is taken from the old capture: Not its steps, its times or its keymap. The new capture is
written as `inject` writes one, with the times of this run, and its `action` record has one more field,
`replay_of`, with the route the replayed capture came through, the version that wrote it and when it was
closed. The old file's name is not recorded. A file that is not a capture, a capture that holds no
injection, and one that holds more than one action are refused with exit code 2 before anything is opened.

```bash
dsido wlr inject text "hello" --out sway-inject.json        # on Sway
dsido eis replay sway-inject.json --out gnome-inject.json   # the same action on GNOME, through libei
dsitell compare sway-inject.json gnome-inject.json          # what differs, and each route's timing
```

### The kernel route and its helper

`dsido` opens nothing itself. It starts `dsido-uinput` (looked for beside `dsido`, or named with `--helper`),
hands it the steps as one line of JSON, and records what the helper reports.

How privilege is checked: The one right the helper needs is to open `/dev/uinput` for writing, and the
kernel decides it. The helper first reports who it runs as and the node's owner and mode, then tries the
open. A refusal is reported as refused with those facts, and a machine with no node as not available. The
helper changes no permission, loads no kernel module and asks for no password. It takes no path, command or
name from its request, bounds everything in it (4096 steps, key codes up to `KEY_MAX`, pauses of a second at
most), and refuses to run with an effective user or group other than its real one, which is what a
set-user-ID installation would give it. `dsido` never raises its own rights: `--elevate-with <program>`
names the program that starts the helper (for example `sudo`), and that program asks whatever it asks.

The helper creates one device named `dsido virtual input` with only what the steps need (for a touch a
touchscreen with multitouch slots, which is a device of another kind and has nothing else), waits `--settle-ms`
(default 500) for the desktop to pick it up, reports the settle as a record of its own, writes the steps,
each as a frame that ends in `SYN_REPORT`,
waits `--settle-after-ms` (default 250) for the desktop to take the last of them, and removes the device.
Its input reaches every program that reads input devices. Each run makes a device of its own, so two
commands in a row are two devices, and the desktop's seat gains and loses what the device brings each
time: A touch capability that comes with the tap's device goes with it, and comes again with the drag's.
The capture holds the device's whole time in stamps: `requested` and `created` on `device_created`, and
`first_event`, `last_event`, `destroy_requested` and `destroyed` on `device_destroyed`, and
`settle_started` and `settle_ended` on `settle`. A step's `requested` is read after the settle, so neither
the settle nor the device's creation is in a figure of a step.

### Input to pixels

The closed loop ends where an input event reaches a window. What a person at a remote desktop feels ends
later, where the changed pixels reach whatever captures the screen. Measuring that takes pixels that say
which frame they are, so a window of the toolkit draws a screen marker: A block of 9 by 9 black and white
cells in its top left corner, 24 pixels a cell, that encodes the number of the frame in 16 bits with a
CRC-8 over them (`dsido help screen animate` has the layout). A capture taken with `--read-markers` looks
for it in each buffer and records the number it read, where, and how sure it is. It stores no pixel. Of a
buffer in which it decoded no marker it records what the rows held as figures from which no image can be
rebuilt: How many pixels were zero, the one value every pixel had where they all had one, how many
distinct values there were up to 256, the smallest and largest byte in each place of a pixel, and how many
rows were the first row again. `dsitell glass` sums them in one line.

Two measurements come of it. Both need every capture taken on one machine since one boot.

```bash
# What a capture route delivers of a changing screen, and when.
dsido screen animate --rate 60 --duration 10 --out animate.json &
dsisee capture probe --read-markers --duration 8 --out capture.json
dsitell glass animate.json capture.json

# An input event, followed to the pixels.
dsisee input witness --markers --duration 30 --out witness.json &
dsisee capture probe --read-markers --duration 20 --out capture.json &
dsido wlr inject text "hello" --out inject.json
dsitell glass inject.json witness.json capture.json
```

`dsido screen animate` is in `dsido` because it changes what the screen shows, at a rate of its own and for
no other reason. The witness with `--markers` is still `dsisee`'s: It paints only its own window, and only
in answer to an event the desktop delivered to it, as it did before; what it paints is what changed.

`dsitell glass` names the capture route and gives each figure with its clock. The instrument's own stamps
are on one clock, and give the lengths: From a step being requested to its event being delivered, to the
frame committed in answer, to the captured buffer that shows it arriving, and the whole from the first to
the last. The time the compositor says a frame was presented is on the clock the compositor names. The
two legs that end or begin there, `glass.committed_to_presented` and `glass.presented_to_captured`, are
computed in one case: The compositor named that clock by POSIX id (`wp_presentation`'s `clock_id` event),
the header of each capture records the id of the clock its instrument stamped with, the ids are the same
number, and the captures name one machine and one boot. The figure's line then says that it rests on that
check and names the clock id. In every other case, a capture of a build from before the header recorded
the id among them, the two legs are listed as not computed, with both clocks and the reason, and the time
the window was told of the presentation stands in their place as an upper bound. `dsitell loop` treats
`loop.delivered_to_presented` the same way. For an animation the report also says which frames the
compositor presented and no buffer showed.

On the portal route the buffers are often DMA-BUFs. One is read in two cases, and each reading's
`read_path` says which. Where the PipeWire client library mapped it, which the library does only when the
buffer's producer set the `MAPPABLE` flag, it is read in place. Where the library did not, and the
stream's format is fixed on the linear modifier (`0x0`), it is read through a helper: A small crate of
this repository, `crates/lamco-dmabuf-read`, that maps the buffer read-only, copies the rows asked for
between a `DMA_BUF_IOCTL_SYNC` that starts a read and one that ends it, and unmaps. It is the one place
here with `unsafe` code; the main package forbids it as before, and a test fails if the keyword appears
anywhere else. The helper is in a build with the `pipewire` feature only, and the screen cast's stream
reader is its one caller. What it copies is searched for the marker and dropped, and a capture still
holds no pixel.

A DMA-BUF the instrument allocated itself with `--buffers dmabuf` on ext-image-copy-capture is read
through libgbm's own read-only mapping (`gbm_bo_map`), whatever modifier libgbm chose: The mapping gives
linear rows of any buffer libgbm made, copying back one that is tiled. On virtio-gpu with virgl no
marker has been found through it on two desktops, while shared memory found every one (see the table of
runs). The reading's `read_path` is `libgbm map (gbm_bo_map), read-only`
and its `map_stride` the stride the mapping laid the rows out at. A mapping libgbm refused is recorded as
not read, with libgbm's words and the path, and raises `CAP-012`. `--no-dmabuf-map` turns this off too.
Until 2026-12-04 such a buffer was read through the helper, and only a linear one.

Every other DMA-BUF is recorded as not read, with the reason: One of a format that names no modifier but
the implicit one, whose layout is the driver's own (`DMA-BUF not mappable`, with the data flags it came
with); one whose format is fixed on a modifier other than the linear one, mapped or not (`modifier
<number> is not linear`); and one a step of the helper was refused for, with the call and the kernel's
error, which is also the finding `CAP-012`. `--no-dmabuf-map` turns the helper off, so that a capture
says what one said before the helper existed. `--modifiers linear` asks the compositor for DMA-BUFs in
the layout that is read, and `--memory-buffers` for shared memory, which is another path through the
compositor.

```bash
dsido screen animate --duration 20 --out animate.json &
dsisee capture probe --route portal --modifiers linear --read-markers --duration 15 --out linear.json
dsitell glass animate.json linear.json
```

The helper has been run against the buffers of one graphics driver, on 2026-11-28 and on 2026-11-29:
KWin 6.7.4 on a function of an Intel Arc Pro B60, where it mapped 592 of 592 buffers read-only in the
first run and every marker was decoded, and 72 of 72 linear DMA-BUFs in the second, of which the markers
of 64 were decoded. Whether another driver lets a client map its buffers at all, what a sync costs there,
and whether the rows are where the stream's stride says, only a run on that driver shows.

### The cursor as metadata

A remote desktop server usually asks a screen cast for the cursor beside the frames, so that it can draw
and move the cursor without a new frame. `--cursor-mode metadata` on the portal route asks for that, and
the capture then says what came:

```bash
dsisee capture probe --route portal --cursor-mode metadata --duration 15 --out cursor.json
dsido eis inject move --by 40,0 --out move.json        # meanwhile, in another terminal
dsitell timing move.json cursor.json
```

- How many buffers carried a cursor metadata block, and how many of those name a cursor. A block whose
  `id` is 0 is SPA's "no cursor information here", and is counted apart.
- In how many buffers the position differs from the buffer before, and whether the new position came
  with a frame or in a buffer that holds no bytes, which is how a producer sends a cursor that moved
  over a screen that did not change.
- How many buffers carried a bitmap, and how often the image changed. A capture holds the image's size,
  its hotspot, its length and its SHA-256, and never the image.
- `portal_screencast.cursor.position_interval`, with an estimated rate of position updates, which
  follows the pointer's own motion and is no rate of the display; `.image_interval`; and
  `.position_to_frame`, how long a position that came alone waited for the next frame, which is as long
  as the screen stays unchanged and no latency.
- With a capture of a pointer motion `dsido` made meanwhile, `portal_screencast.cursor.motion_to_position`:
  From the motion being requested to the first buffer after it whose cursor position differs.

Every time is the arrival of a buffer on the instrument's clock: When a consumer of the stream learned of
the cursor, not when it moved. A cast asked for the cursor as metadata whose buffers carry no cursor block
raises `CAP-013`. The counts and the hash of the cursor's image were run on KWin 6.8.2 on 2026-11-29; the
table under "What has been run on a real desktop" says what that run gave. The three lines of `dsitell
timing` and `CAP-013` have not been run on a desktop.

### Long runs and load

Most figures of this toolkit rest on a few hundred samples of an idle machine. A long run and a load say
what a desktop does over hours and under pressure.

`--soak <duration>` (as `90s`, `30m` or `2h`) is taken by `dsisee capture observe`, `dsisee input witness`,
`dsisee portal probe` and `dsido screen animate`. It replaces `--duration`, lifts the default limit on
frames or events, needs `--out`, and writes the capture to that file as a stream while the run goes: One
line of JSON for the header, one for each record, and one that closes it. So:

- **Memory is bounded.** A dissector hands over what it recorded at each turn of its loop, and the records
  then leave memory. What a run holds is the records of one frame (the two Wayland capture protocols and the
  animation), of one event of the stream, which is one buffer and what was read of it (the portal route), of
  a quarter second of events (the witness) or one record (`portal probe`), and a buffer of 64 KiB in front of
  the file.
- **A kill keeps what was recorded.** The file is flushed after every hand-over. A run that is killed or
  crashes leaves a stream with no closing line, and perhaps half a line at its end. Every `dsitell` command
  reads it as far as it goes and says that it is unclosed (finding `SOAK-004`).
- **The file is capped.** The run ends itself when the file reaches `--soak-cap` (default 4G, 0 for none),
  writes its closing line, says so, and exits 1 (finding `SOAK-003`). There is no rotation: One run is one
  file.
- **Progress** is said on standard error every `--soak-progress` (default 60s, 0 for never).
- **The machine is on record.** The run records the processors, load averages and memory `/proc` lists, at
  its start and at its end, each `dsido load` that was running and each idle inhibitor a `dsido` command
  held.
- **The session is on record.** See "The session during a run", below.

`capture observe` takes `--soak` on all three capture routes. On the portal route, which is the one GNOME
and KDE have, the session's records are written before the stream is read, and then the records of each
event of the PipeWire stream as the event ends, with `--read-markers` too. A session that asked for a
virtual monitor has the records of its output watch written when the session has ended, after the
stream's, each with the time it arrived. The other commands that record for a window do not take
`--soak`.

```
(dsido screen animate --soak 30m --out animate.jsonl; touch animate.done) &   # change for the capture to see
dsisee capture observe --soak 31m --until-file animate.done --out idle.jsonl  # an idle machine
dsido load cpu --workers 8 --duration 35m --out load.json &    # then the same under load
dsisee capture observe --soak 30m --out loaded.jsonl
dsitell timing loaded.jsonl --series wlr_screencopy.ready_interval --bucket 1m
dsitell compare idle.jsonl loaded.jsonl --fail-on timing,findings

dsisee capture observe --route portal --soak 30m --read-markers --out cast.jsonl   # GNOME and KDE
dsitell timing cast.jsonl --series portal_screencast.buffer_interval --bucket 1m
```

`dsitell timing <capture> --series <figure>` follows one figure over time: Its distribution over the whole
run, the count of lengths over each `--over` threshold (or over ten times the median), the five longest with
when they happened, the rate at the start of the run against the rate at its end, and a row for each
`--bucket` of time with its count, median, 95th percentile and maximum. The 99th percentile is given only
from 100 lengths and the 99.9th only from 1000. It prints text, `--markdown` or `--json`. A stream is read
one line at a time, and what is kept is eight bytes for each length, so the size of the file is no limit.
Every other `dsitell` command reads a stream whole into memory, as it reads any capture, and needs several
times the file's size for it (an estimate, not measured): A stream of gigabytes is for `--series`.

A capture that runs beside an animation and outlasts it records the still screen at its end: A frame a
second, or none. Three things keep that out of the figures. `dsisee capture observe --until-file <path>`
ends the capture when something appears at the path, so the animation's shell ends it with a `touch`; a
path was chosen over a marker frame that would mean the end because it needs no pixel to be read, works
on every route, and ends a capture beside anything. `dsitell timing <capture> --series <figure>
--animation <animation capture>` counts only the lengths that began and ended while the animation was
presenting, from its first commit to its last, and says how many it left out on each side; `--from` and
`--until` do the same by offsets from the start of the capture. And `dsitell health <capture> --animation
<animation capture>` holds `SOAK-001` and `SOAK-002` to the same span. `dsitell glass` counts the buffers
that arrived before the first marked frame or after the last apart, and not as repeated. Under its table
`--series` says when the first or the last bucket is partial, and how much of it is covered.

`dsitell compare` says, for each of its two captures, the load it was taken under, from the capture's own
records of the machine's state, and a capture that recorded none says that and is never called idle.
`dsitell health` raises `SOAK-001` for a figure with lengths over ten times its median among at least 100,
and `SOAK-002` when a capture route delivered under 80 percent as much at the end of a run as at its start.
Neither decides a route's state: A route that delivered frames works.

#### The session during a run

A ten minute screen cast on KWin 6.8.2 ran at 60 buffers a second for five minutes on 2026-11-28. Then
KDE's idle timer locked the session and switched the display off, the capture fell to about two buffers a
second, and 183 buffers showed no marker. The capture raised `SOAK-001`, `SOAK-002` and `CAP-007` and held
nothing that said why. Three things were built for it.

**The watch.** Every command that records for a window, makes a long run or drives the machine has the
display session followed while it runs: The login session the compositor runs in. It is looked for in
four ways, and the first that names a session is taken: The session logind names for the process on the
other end of the Wayland socket (`GetSessionByPID` of the process the kernel names with `SO_PEERCRED`);
the `Display` session of the user's object; a session of the user on a seat with the type `wayland` or
`x11` and the class `user`; and last the session of the command's own process. The capture says which
found it and why, with every answer on the way and every session that was a candidate. A command started
from an SSH login is in another session than the display's. The first watch followed the command's own
session, and on 2026-11-28 such a run on KWin 6.8.2 said the session never locked while the graphical one
was locked. Now that session is read at the start and at the end and recorded apart
(`instrument_session`), and every report names the session it followed and says the command ran in
another. The watch holds the display session's `LockedHint`, `IdleHint`, `Active` and `State` at the
start and at the end, each `PropertiesChanged` of the session between, and
its `Lock` and `Unlock` signals, each with the time it arrived, and with logind's own time of the idle
hint (`IdleSinceHintMonotonic`) where logind gave one. Where the compositor advertises
`zwlr_output_power_manager_v1`, each output's power is followed too (`on` or `off`); where it does not,
the capture says the power was not read. KWin's own `org_kde_kwin_dpms` is not read. Nothing is called
that changes the session, and `dsisee observe` and `dsisee check`, which read once, write no watch.

**The lenses.** A span begins when the first of four things becomes so and ends when none is: Locked,
idle, not the active session, an output switched off. `dsitell timing --series` states the spans, counts
the lengths of the figure that reached into one, says how many of the stalls did and whether a rate that
fell fell there, and with `--exclude-locked` leaves those lengths out. `dsitell health` states the spans
and raises `SOAK-005`; `SOAK-001`, `SOAK-002` and `CAP-007` then say when their own evidence lies in a
span. `dsitell glass` says how many frames were committed and buffers read in one. A capture with no
watch says nothing of its session and is never read as one that stayed unlocked, and a desktop that sets
none of the four signs leaves no span.

**The inhibitor.** `dsido session inhibit --what idle --duration <duration>` holds the session awake,
and `dsido screen animate --inhibit-idle` does the same around an animation. It is `dsido`'s because it
changes how the machine behaves; `dsisee` has no such flag. Two interfaces are asked:

- logind's `Inhibit` with what `idle` and mode `block`. By `org.freedesktop.login1(5)` of systemd 257 that
  holds off logind's own "automatic idle logic", its `IdleAction`, which is `ignore` unless configured.
  The manual says nothing of a desktop's own lock or blanking timer, so the tool does not claim the lock
  stops one. The record holds logind's `IdleAction` and its `BlockInhibited` after the call.
- `org.freedesktop.ScreenSaver.Inhibit` on the session bus, only where something owns that name and its
  object's own description declares the call as taking two strings and answering with a number. Which
  program owns the name is read from the bus and recorded, with six more names that are only looked up.

That a desktop honors either is not asserted: It is read from the capture. On KWin 6.8.2 on 2026-11-28
the inhibitor held off the lock for a run of 6.5 minutes. The watch runs beside the inhibitor, and a
session that locked, went idle or blanked while a lock was held raises `SOAK-006`. Both locks are given back when the command ends, on a signal too, and a
process that is killed loses them with its descriptor and its bus connection. A capture taken meanwhile
lists the inhibitor in its `display_session` and `machine_state` records.

```
dsido session inhibit --duration 12m --out inhibit.json &                        # hold the session awake
dsisee capture observe --route portal --soak 10m --read-markers --out cast.jsonl
dsitell health cast.jsonl inhibit.json                                           # SOAK-005, SOAK-006
dsitell timing cast.jsonl --series portal_screencast.buffer_interval --exclude-locked
```

#### The machine during a run

A session measuring a compositor on 2026-12-04 had to record the compositor's processor time and the
virtual machine's steal with other tools beside each capture, and the two could not be set against the
capture's own window afterwards. They are now in the capture.

Every command that records for a window, makes a long run or drives the machine writes a `machine_state`
record when it starts and when it ends. Through release 0.4.2 only a run with `--soak` and `dsido load`
did. Beside the load averages, the memory and the loads of this toolkit that were running, the record
holds two sets of counters, in the kernel's clock ticks, with the tick rate beside them:

- The first line of `/proc/stat`: The time all processors spent in each state, `steal` among them.
- The processor time, in user and in system mode, of the compositor's process, from its
  `/proc/<pid>/stat`, with its number, its name and when it started.

The process is found once when the command starts, and never looked up by a name. The instrument opens a
Wayland connection of its own, and once the compositor has answered on it, asks the kernel which socket is
the other end of it (`NETLINK_SOCK_DIAG`) and which process holds that socket (`/proc/<pid>/fd`). That
process is the compositor, also on a desktop whose socket is made by another process, as KWin's is by
`kwin_wayland_wrapper`. The record also names the process that made the socket, which the kernel gives
through `SO_PEERCRED`, and every process found holding the other end.

The kernel answers that question through its `unix_diag` module, and loads it when it is asked and the
module is not loaded. The instrument loads no module, so it asks only where `unix_diag` is already loaded
or built in, which on a kernel that builds it as a module, as Debian's does, it often is not. Where it is
not, where no process that holds the other end can be read, or where several do, the process is the one
that holds the listening socket: `/proc/net/unix`, which any user may read and which loads nothing, gives
the inode of the socket bound to the display's path, and `/proc/<pid>/fd` the processes that hold it. Where
a wrapper that made the socket and a child of it both hold it, the child is taken. Where that finds no one
process either, the record is of the process that made the socket, says so, and says why for each lookup. On a desktop whose socket a
wrapper makes, the figure is then the wrapper's and not the compositor's. Where there is no Wayland socket,
or a file cannot be read, the value is recorded as not read with the reason.

`--machine-every 1s` adds a reading each second. The capture holds counters only. `dsitell timing`
subtracts the first reading from the last and gives what the process and the machine spent between
them, with the two records it rests on, and so does the report a run with `--soak` prints:

```
dsisee capture observe --duration 20 --out capture.json
dsitell timing capture.json
  ...
  The process at the Wayland socket (pid 1423, `cosmic-comp`): 1290 ticks in user mode and 310 in
  system mode at 100 ticks a second: 16.000 s of processor time, 0.800 of one processor over that
  time  [records 0, 4521]
  All processors: 12 of 16003 ticks were steal (0.07%); ...  [records 0, 4521]
```

It is a reading and no verdict: No threshold is applied and no finding is raised. The readings at an
interval are in the capture for a reader to subtract; `dsitell` gives the whole window.

### The audio loop

Timing a sound from playing to hearing takes a stream at each end, and both need a build with the
`pipewire` feature.

```bash
dsisee audio stream --duration 10 --expect 5 --out stream.json &   # start the watcher first
dsido audio play --repeat 5 --out play.json                        # then play
wait
dsitell audio play.json stream.json
```

`dsido audio play` makes a sound. What it plays is a marker made to be found exactly and not guessed at: A
maximum length sequence, the 2047 bits an 11-bit shift register with the feedback polynomial x^11 + x^2 + 1
puts out before it repeats, each bit one chip of plus or minus the level, held for two samples. That is
4094 samples, 85.3 ms at 48 kHz, of faint hiss. It was chosen over a tone or a chirp because it is made
with integer arithmetic, so the driver and the watcher's detector compute the same samples and neither
needs a file; because its correlation with itself has one peak one sample wide, so its place in a stream is
one sample and not a range; because its energy is spread over the band, so it is quiet for its energy and
is found up to 12 dB below other sound; and because two samples a chip keeps most of it below a quarter of
the sample rate. The default level is -40 dB relative to full scale, a hundredth of it.

The detector is a normalized correlation over the last 4094 samples: 1 for the marker alone at any volume,
and counted at 0.25 or above, where sound that is not the marker scores about 0.02. The marker is defined
at 48 kHz, and both streams ask for 48 kHz, one channel, 32-bit float, which each stream's own converter
turns into what the sink runs at. A stream that settles on another rate is not searched, and the capture
says why: Nothing is resampled here.

What `dsitell audio` reports, each figure with its clock:

- **Measured, on the instrument's clock:** `audio.played_to_heard`, from the buffer that begins a marker
  being handed to the graph by the driver to the marker's first frame arriving at the watcher. A marker
  always begins on the first frame of a buffer, so the near end is a time the driver read. The far end is
  worked out: The arrival of the buffer that holds the marker's first frame, plus that frame's offset in
  the buffer at 48 kHz. It is uncertain by one buffer period of the monitor stream at worst, 21 ms at the
  usual 1024 frames, and every pair carries that figure. `--latency <frames>` on the watcher asks the graph
  for smaller buffers and narrows it.
- **Reported by PipeWire, and not measured here:** The delay each stream gave for itself in its time
  report (`pw_time.delay`), converted from ticks at the rate the same report gave. It is listed beside the
  measured time and never added to it or taken from it.
- **Not computed:** Any duration between a time PipeWire gave a buffer and the instrument's arrival time
  for it. They are two clocks, and `dsitell timing` lists the pair as refused.

The two captures have to name one machine and one boot, and `dsitell audio` refuses them otherwise. It
also says whether both streams were linked to one node, since a marker played into one sink is not heard on
another's monitor. What the client does not read is recorded as not read, with the reason: The graph's
position, which reaches a stream as a raw pointer this program is built without the means to follow, and
the stream's clock read at the moment of a call, which the client library has no binding for.

Both streams have been connected to a PipeWire daemon on a live desktop; see
[What has been run on a real desktop](#what-has-been-run-on-a-real-desktop).

## dsitell commands

`dsitell` never touches the live system. Every command reads capture files that `dsisee` or `dsido` wrote,
or standard input when no file is given or the file is `-`. Standard input has to be a pipe or a file: With no file named
at a terminal, the command says so and exits 2.

| Command | What it does |
|---|---|
| `health [<capture>...]` | The health summary of a capture, built only from its records: Eight functions, each with a state and the records the state rests on, one line for the draft remote desktop server interface that decides no state, then the findings. `--fail-on-absent` and `--junit <file>` are for automated checks. |
| `loop <injection> <witness>` | The closed loop: Pairs each step `dsido` injected with the event `dsisee input witness` recorded for it, and gives the time between them as distributions. Refuses two captures that do not name one machine and one boot. Exit code 1 when a step was not seen. An event that arrived after the injection capture ended is paired with no step. When the witness window was without the keyboard focus while key steps were sent, as it is behind a permission dialog, the report says so and puts the key steps not seen down to the focus and not to the route. |
| `glass <animation> <capture>`, `glass <injection> <witness> <capture>` | Input to pixels: Pairs each frame a window committed with a screen marker with the captured buffer that shows it. With an animation, the time from a commit to its buffer, and the frames the capture route dropped or showed twice. With an injection and a witness taken with `--markers`, each step's path from being requested, to delivered, to committed, to the captured buffer, each figure with its clock named. Exits 1 when a frame that was presented was not captured. |
| `clipboard <set> <watch>` | The clipboard's closed loop: Pairs the content `dsido clipboard set` offered with what `dsisee clipboard observe --read` read, by length and SHA-256, and gives the time from the selection being asked for to the watcher being told of it, from there to the content having arrived whole, and the round trip. A selection the watcher found already there when it bound (`initial`) was not seen being set, so the two figures that start at the set are left out for it, with the reason, and the figures of the read stand: Start the watcher before the set to get them. Refuses two captures that do not name one machine and one boot. Exit code 1 when the content did not come back. |
| `audio <play> <stream>` | The audio loop: Pairs each marker `dsido audio play` played with the marker `dsisee audio stream` heard, and gives the time from playing to hearing as a distribution over the markers of the run, with its uncertainty, apart from the delay each stream reported for itself. Refuses two captures that do not name one machine and one boot. Exit code 1 when a marker was not heard. |
| `timing [<capture>...]` | Every duration the capture supports, in one form: Name, count, minimum, median, 95th and 99th percentile, maximum, jitter, the clock, and whether it is measured or estimated. For each capture whose `machine_state` records hold processor times, also what the compositor's process and the machine spent from the first reading to the last, in clock ticks, with the two records it rests on, and how the process was found. Where it holds the server end of the instrument's connection and another process made the socket, that process is named too. |
| `compare <baseline> <candidate>` | What differs between two captures: The environment and versions, how each dissector fared, what the Wayland registry and the portal advertise, the portal's capabilities, the state of each function and route, the findings gained and lost, and every timing figure side by side. `--fail-on <class>` makes a regression of that class exit 1, and `--junit <file>` writes one test case per class. |
| `matrix <capture>...` | Several captures side by side, one column each: Functions and routes with their states, the findings raised, and each timing figure's median. Text, `--markdown` or `--json`. |
| `replay [<capture>...]` | Reads a capture again with this build's lenses, says which build wrote it and which reads it, names the mechanisms this build has no lens for, and sets a reading stored in the file against this build's. `--out <file>` writes the capture with the new reading beside its records. |
| `bundle <capture> --out <file>` | Writes a redacted copy of the capture, with its health summary and findings appended, and prints what kinds of value were replaced and how many. |
| `scrub <directory> --out <directory>` | The publishable form of a set: Every capture of a directory redacted as one set, so that one real value is one placeholder in every file, with a `MANIFEST.json` of each file's size and SHA-256. |
| `findings [<id>]` | Lists the catalog of findings, or explains one. Reads no capture. |
| `help` | Command help. |

### health

It reports by function, in this order: Session, compositor and protocols, portal, capture, input,
clipboard, audio and outputs. The clipboard has three routes (ext-data-control-v1, wlr-data-control, and the
portal's Clipboard interface on a RemoteDesktop session), and audio two (PipeWire sinks and sources, read
from the graph; the playback route is also decided by the records of a stream on a sink's monitor and of
the stream that plays the marker, where a capture holds them: Working when buffers arrived or the graph
took the marker's buffers, broken when a stream failed, delivered nothing, or heard fewer markers than it
was told to expect). The outputs have five routes that read: wl_output with xdg-output, KWin's
kde_output_device_v2 (read from one global for each output or from the devices its registry hands out, and
the route says which), wlr-output-management, Mutter's DisplayConfig and KScreen. They have a sixth,
KWin's kde_output_management_v2, which only changes outputs: It is listed from the registry, and in a
capture `dsido output set` wrote on KWin what the driver did decides its state. The drivers for
wlr-output-management and for Mutter's DisplayConfig are read under those two routes. A desktop that offers neither data-control protocol, as GNOME does, is reported as that, with the
finding CLIP-002, and is not a fault.

Each function gets one of exactly these states:

| State | Meaning |
|---|---|
| `working` | An observation shows it working. |
| `present` | The pieces are there, and nothing exercised them. |
| `absent` | It was looked for and is not there. |
| `broken` | An observation shows a failure. |
| `not examined` | No dissector looked, with why: Not available, skipped behind a gate, refused, failed, timed out, or not in the capture. |
| `tried and failed` | A route was tried and the instrument could not carry the attempt through: A buffer it had to make for the route (`--buffers dmabuf`) was not made, at the step and for the reason the statements give. It says nothing against the desktop, raises no finding and never fails the command. |
| `assumed` | The only basis is the built-in table. The summary says so and gives the table's stated basis, or that it has none. |

No state is given without something in the capture under it. Every statement in the summary carries the
indexes of the records it rests on, counted from zero in the capture's `records` list, or names the
dissector whose outcome it reports, so a reader can go from a verdict to the evidence.

Capture and input each have more than one route, and which a desktop has is its design:

| Function | Route | Read from |
|---|---|---|
| Capture | ext-image-copy-capture-v1 | The registry (the manager and the output source manager), and the frames when the capture dissector ran |
| Capture | The ScreenCast portal and PipeWire | The session, streams and buffers when the screen cast dissector ran; otherwise the portal's interfaces, and whether `pw-dump` could read the graph |
| Capture | wlr-screencopy | The registry (the manager), and the frames when the capture dissector ran |
| Input | libei through the RemoteDesktop portal | The portal's RemoteDesktop interface and its version, and the connection when the libei dissector ran |
| Input | The wlroots virtual keyboard and pointer protocols | The registry, and the steps when `dsido wlr inject` wrote the capture |
| Input | The kernel's uinput | `/dev/uinput` and who the capture was taken as, and the steps when `dsido kernel inject` wrote the capture |
| Input | The InputCapture portal (input toward a program) | The portal's InputCapture interface, and the session, zones, barriers and activations when the input capture dissector ran |

GNOME and KDE advertise no capture protocol and capture through the portal and PipeWire; a wlroots desktop
has no RemoteDesktop portal and takes input through its virtual input protocols. So a route that is absent is
not a problem while another is there. A function with routes is `broken` when a route was exercised and
failed, and otherwise takes the state of its best route. It is `absent` only when every route with a
dissector was looked at and none is there.

The portal function is read from the `portal` dissector's records when the capture has them. A capture of
one command that opened a portal session itself (`capture observe --route portal`, `eis probe`) lists no
`portal` dissector, and its portal function is read from the session's own records instead: Each call it
made, with the time the portal took, and the version of the interface it read. It is `working` when the
session did not end in a fault, and says that the interfaces the frontend exports were not read.

The overall line is the worst state among the functions that were examined. What was not examined, and what
is assumed, is counted beside it and never folded in.

`absent` is a claim about the desktop, so it is not given for what the instrument could not ask. A capture
taken where `WAYLAND_DISPLAY` was not set, as from a remote shell that did not export it, shows the
compositor and every route through the Wayland display as `not examined`, with the reason "WAYLAND_DISPLAY
was not set in the instrument's environment", and raises WL-001. The session's state then rests on what
logind lists, whatever session the instrument's own process was in.

The same holds for a service that is started on demand. A session in which nothing has called the portal yet,
a freshly started one for example, has no owner for `org.freedesktop.portal.Desktop`, and the `frontend`
record says whether D-Bus lists the name as activatable. When it does, the portal and every route through it
(the ScreenCast, RemoteDesktop, InputCapture and Clipboard routes) are `not examined`, with the reason "not
running; D-Bus can start it on demand; `--wake-portal` has dsisee do so", and the finding is PORTAL-008, of
level info. Only a name that is neither owned nor activatable, or one that still has no owner after dsisee
asked D-Bus to start it, makes the portal and its routes `absent`, which is PORTAL-001, a problem. A capture
that does not hold whether the name is activatable decides neither and raises neither. The display
configuration services of GNOME and KDE and the draft remote desktop interface's names are read the same
way. `compare` counts a move from `present` to `not examined` under `coverage` and never under `health`, and
calls no portal interface missing from a capture whose portal was not running.

Not in the records: Whether PipeWire was running before `pw-dump` connected to it. Where systemd starts the
daemon for its socket, that connection is what starts it, so a capture cannot tell a daemon that was up
from one the instrument's own read started, and when `pw-dump` fails the records do not hold whether the
socket exists or whether a unit would be started for it. Telling these apart needs two more reads before
`pw-dump` runs, neither of which is built: The socket's path and whether it exists (`PIPEWIRE_REMOTE`, or
`pipewire-0` in the runtime directory), and the active state of `pipewire.socket` and `pipewire.service`
from the user's service manager.

What `health` does not do:

- It reports a route as `working` only for what a dissector exercised: Frames through
  ext-image-copy-capture or wlr-screencopy, buffers of a screen cast, and the libei connection. The
  ScreenCast portal route is `working` when a capture holds `buffer` records, `broken` when a session was
  opened and none arrived or opening it failed, and `present` when the session was opened and the stream
  was not read, which is all a build without the `pipewire` feature can record. An input route is `working`
  only in a capture a `dsido` injector wrote, since `dsisee` sends no input: The virtual input protocols and
  the kernel's uinput are `present` at most in a capture `dsisee` took.
- It cannot tell which login session the capture was taken in. A logind statement names the session it is
  about, and "a graphical session is locked" means one of them.
- It reads one capture at a time. Given several, it prints a summary of each.

### Findings

Each thing worth telling someone is a finding: An identifier that never changes meaning once released, a
severity (`info`, `notice` or `problem`), a one-line statement, the records it rests on, and an explanation
with what a person can do. `dsitell findings` lists the catalog, and `docs/reference/findings.md` is the same
catalog as a page, generated from the code.

| Family | About |
|---|---|
| `ENV-` | The capture and the machine it was taken on |
| `SES-` | The login session |
| `WL-` | The Wayland display |
| `PORTAL-` | The XDG desktop portal |
| `PW-` | PipeWire |
| `CAP-` | Screen capture |
| `INPUT-` | Input |

### timing

A single length is a line with a count of 1, in the same form as a distribution of thousands. The lines, each
present when the capture has the records for it: The capture's whole window and the CPU time the instrument's
process used (the instrument's own cost); how long each dissector took; each step of opening the libei
connection, with the wait for a person shown apart and marked as such; request-to-ready and the interval
between ready events for captured frames; the interval between presentation times, on the compositor's
clock; for a screen cast through the portal, each step of opening the session with the dialog wait apart,
the time from the portal answering Start to the first buffer, and the interval between buffers, once by
arrival on the instrument's clock and once by the producer's `pts` on its own; and PipeWire driver and
follower cycle times, on the clock PipeWire reports; for the clipboard, how long each read of content took
and how long the driver took to write it, and with a set and a watch capture together the time from set to
seen, from seen to received and the round trip; and for an output change on any of the three routes, from
each test, apply and restore to the desktop's answer and to the events it caused in the desktop's own
interface (a head event and the manager's done of wlr-output-management, Mutter's MonitorsChanged, a device
event of KWin), and with a watcher's or a screen capture's capture taken meanwhile, to the first wl_output
or xdg_output event an independent client received and to the capture stream describing itself anew; for a
portal session that sent a restore token, its Start under a name of its own, `start_with_token`, set
beside the Start through the dialog where the captures hold both; for a session that asked for a virtual
monitor, from Start being answered to the output appearing and from Close being answered to its removal; for the audio streams, the interval between the buffers of each, on the
instrument's clock and, for the stream on a monitor, also between its time reports on PipeWire's, how long
the driver took over each buffer, the delay PipeWire reported for each stream, which is its figure and is
marked estimated, and with a play and a stream capture together the time from playing to hearing; for an
animation, from each tick being due to its commit, and the interval between commits and between presented
frames; for a capture that read markers, what reading each buffer cost; and with the captures of an
input-to-pixels measurement together, the figures of `dsitell glass`, named for the capture route. Each
capture route has its own names
(`ext_image_copy.`, `wlr_screencopy.`, `portal_screencast.`) and the three are never pooled. Rates are
derived from medians and marked estimated.

With `--series <figure>` the command follows one figure through one capture over time, in the place of
this report: See [Long runs and load](#long-runs-and-load).

Two things are refused, and said. A duration whose two stamps are on different clocks is not computed: It is
listed under "Not computed" with the two clocks. And several captures are pooled into one report only when
all of them name the same machine identifier and boot identifier; otherwise the command says why and exits 2.

One kind of duration with two clock names is computed, and its line says so: A leg of `dsitell glass`
between the time the compositor says a frame was presented and a stamp of the instrument's, when the
compositor named the clock id the capture headers record for the instrument, on one machine and boot. The
line is followed by the check it rests on, with the clock id. Without that check the leg is under "Not
computed", with the reason.

### bundle

Replaces fifteen kinds of value with placeholders such as `<user-3fa9c2d1>` and `<bus-07be41c9>`: Login
names, user and group identifiers, host names, the machine identifier, home directory paths, login session
identifiers, bus unique names, the identifier `KWin` gives an output, MAC, IPv4, IPv6 and mail addresses,
window titles, and the titles PipeWire holds of a stream. Window titles are those of the windows a capture
taken with `--window` lists: What other programs were showing. The application identifiers of those windows
name programs and are kept, unless `--redact-app-ids` is given; the bundle's statement of what it kept says
which. The toolkit's own two windows keep their titles and identifiers, so that a reader sees which window
a capture took.

A value is learned from the capture's header, from the fields logind, PipeWire and the kernel input
dissector put it in, and from shapes in any text: Paths under `/home/`, `/Users/` and `/run/user/`, the
systemd units of a user and of a session, and bus names. The superuser is never replaced: The login name
`root`, the user identifier 0, the group identifier 0 and the home directory `/root` name nobody and stay
as they are wherever they stand, so a reader, and the health summary of the bundle, can still see that
something belongs to the superuser, as the owner of `/dev/uinput` does. The health summary reads a
replaced identifier as it is written, and the same identifier has the same placeholder, so it still tells
whether the user of a bundle may open that node. Another value is replaced wherever it
stands as a whole word, in a record's member, in the kind of its resource and in every key, text value and
byte value that is text of its payload. A login name, a host name and the machine identifier are matched
without regard to case, the machine identifier also in a UUID's spelling. A text whose slashes are all
escaped (`\/home\/name\/`), as a program's JSON output has them, is read with plain slashes. The four
kinds of address are told by their shape and replaced wherever one stands, whoever's it is; four numbers
with dots that read as a version are left. [SECURITY.md](SECURITY.md) states each rule, with what it takes
that is no address and what it leaves.

The tag is the start of a keyed SHA-256 of the value, so the same real value always becomes the same
placeholder and different values different ones, and the structure stays readable. A machine has one
placeholder in every bundle of its captures, so two files bundled apart still say whether they came from
one machine, and two machines never read alike. The key is made from the machine identifier, which the
bundle no longer holds, so a guess at a login name cannot be checked against a tag. The bundle is still a
capture and every `dsitell` command reads it.

It is a best effort. Kept, and listed as kept in the command's output: The boot identifier, process
identifiers, paths outside a home directory, a home directory elsewhere than `/home` and `/Users`, the superuser's name, identifiers and home,
the names of programs and outputs, what an output interface sent about a monitor (make, model, serial
number and EDID), input devices as the kernel lists them, the wall-clock time and each record's time since
the machine started (which together give the time it was started), the cookie of the PipeWire core, the
locale a program runs in, byte values that are not text, and a value spelled another way than it was
learned in (percent-encoded, in hexadecimal or in base64). A learned name is replaced only where it stands
as a whole word. Where one was left inside a longer word, the last line the command prints begins with
`LOOK THESE OVER` and gives the count by kind. Read a bundle before sending it.

### scrub

`bundle` redacts one capture. A set of captures that belong together, the captures of one desktop or of one
comparison, is redacted with `scrub`, which learns the values from every file first: A login name one
capture holds in a known field is then replaced where another has it only in passing, the counts are the
whole set's, and one real value is one placeholder in every file even when the set names several machines.
A machine's own placeholder is the same whether its captures were bundled one at a time or scrubbed as a
set. It takes `--redact-app-ids` as `bundle` does.

`scrub` reads every `.json` and `.jsonl` file of a directory that is a capture, learns the values to
replace from all of them, and then writes each to the output directory under its own file name, with the
same replacement applied to the name. Whether a file is one document or the stream a long run writes is
read from its content, and a copy is always one document, so the copy of `soak.jsonl` is written as
`soak.json`. Each copy is a capture with three more members: `redaction` (the counts for the whole
set), `redaction_covers` (which says so) and `health`. `MANIFEST.json` lists each file with its size, the
SHA-256 of its bytes, its record count and the tool that wrote the capture, then the redaction counts and
how many files were not taken. The names of files that were not taken are printed, each with the reason,
and are not in the manifest. Nothing is overwritten: The command stops when a file it would write is
already there, when two captures would be written under one name, when the output directory is the source,
or when the directory holds no capture.

```bash
dsitell scrub captures/ --out publishable/
sha256sum publishable/*.json          # the same digests MANIFEST.json holds
```

### compare

```bash
dsitell compare before.json after.json
dsitell compare baseline.json candidate.json --fail-on all --junit compare.xml
dsitell compare a.json b.json --fail-on timing --timing-threshold 10 --timing-min-count 20
```

The first capture is the baseline and the second the candidate. Each is read by itself, with the lenses
`health` and `timing` use, and the two readings are set side by side. The text lists what differs and counts
what is the same; `--json` has every row.

Three rules hold the comparison to what the captures show:

- **Nothing is called missing on a side that did not look.** When the registry dissector did not run in one
  capture, the Wayland globals are not compared, and the report says which capture did not look.
- **A timing figure is a length measured inside one capture.** Figures from two machines or two boots are
  set side by side, and the report says which they come from: One machine and one boot, one machine and two
  boots, two machines, or not known when a capture lacks an identifier. A stamp of one capture is never set
  against a stamp of the other. No difference is taken when the two captures have a figure on different
  clocks, or when the figure is time a person took to answer a dialog; those are listed as not compared,
  beside what each capture's own timing report refused to compute. Where either capture started a portal
  session with a restore token, the Start through the dialog and the Start with the token are listed side
  by side for both captures, since the gap between them is what a token saves. No difference is taken
  between the two kinds.
- **A tail is not claimed from too few values.** A difference is the candidate's median less the baseline's.
  The 95th percentile is compared only when both figures have 20 values or more, and the 99th with 100: With
  fewer, the nearest-rank percentile is the maximum.

A difference is not a verdict. Regressions are listed apart, in five classes:

| Class | Counts when |
|---|---|
| `findings` | The candidate raises a finding of severity notice or problem that the baseline does not |
| `health` | A function or a route is in a worse state, in the order working, present, absent, broken |
| `coverage` | A function or route the baseline examined is not examined in the candidate, or a dissector that ran in the baseline did not |
| `interfaces` | A Wayland global or a portal interface the baseline advertises is absent from the candidate, or advertised at a lower version |
| `timing` | A median that rests on `--timing-min-count` values or more in both captures (default 5) is longer in the candidate by more than `--timing-threshold` percent (default 25) |

The timing class is a policy and the report prints its two numbers. The defaults leave out the figures with
one value, such as the length of the whole capture, which follows how long the command was asked to run.

Without `--fail-on` the command exits 0 whatever differs. With it, the exit code is 1 when a class it names
has a regression (`all` names every class). In the JUnit report each class is one test case: Failed when it
was named and has a regression, passed when it was named and has none, and skipped, with what was found,
when it was not named or when the two captures gave it nothing to compare.

### matrix

```bash
dsitell matrix sway.json hyprland.json gnome.json kde.json
dsitell matrix --markdown captures/*.json > matrix.md
```

One column per capture, headed by the compositor the capture's records name and the first line its version
command printed. The rows are each function and its routes with their states, each finding at least one
capture raises, and each timing figure at least one capture has, as its median and the number of values
under it. A cell with `-` means the capture has no records for the figure. Every cell is read from its own
capture and nothing is computed across columns. Each column carries a clock number: Columns with the same
number name one machine and one boot. The figures about the instrument's own run (`capture.window`,
`instrument.process_cpu`, `dissector.<name>`) are left out unless `--all-timings` is given.

### replay

A capture holds what the machine said and no interpretation, so a capture an older build took can be read
by a newer one. `dsitell replay` does that: It prints which program and version wrote the capture and which
reads it, how many records each mechanism has and which mechanisms this build has no lens for, and then the
health summary and the timing report as this build works them out. When the file carries a reading an
earlier command stored in it (the `health` member `dsisee check` and `dsitell bundle` add), the command
lists each function and route whose state differs, each finding raised now and not then, and each raised
then and not now. A stored reading is never used in place of the records.

What is read again is the records, through the lenses. The parsing a dissector did when it took the capture
(a PipeWire parameter from its bytes, for one) is not done again, since the capture holds its result.

This build reads capture format `v1`. A capture in another format version is refused whole by every command,
with the version found, the program that wrote it and the versions this build reads, and exit code 2.

Sending a capture's action to a desktop again is `dsido <route> replay`, which is another program because it
changes the machine.

## Global flags, output and exit codes

`dsisee` and `dsido` take the same flags, before or after the command:

- `--json`: JSON on standard output in place of text.
- `--verbose`: Debug logging on standard error.
- `--timeout <seconds>`: A limit on the command's working time (default 30; 0 for none). It does not
  cover the window a command was asked to keep open with `--duration`, nor a wait for a permission dialog.
  A command that the limit, Ctrl-C or a termination signal ends while it records writes the capture of what
  it had, with the dissector marked `cut_short_by`, and exits 2, 130 or 143.
- `--junit <file>`: Writes a JUnit XML file with one test case, which fails when the command fails.
- `--machine-every <duration>`: While a command records for a window, also reads the machine's state at
  this interval (as `1s` or `500ms`; 100 ms at least). The readings at the start and at the end are taken
  without it. See "The machine during a run".

`dsisee` also takes `--out <file>`, which writes the command's capture to a file.

The commands that open a permission dialog (`eis probe`, `eis observe`, `observe --allow-dialogs`,
`check --allow-dialogs` and `dsido eis inject`) take `--dialog-timeout <seconds>` (default 120; 0 for none),
which limits the wait for a person to answer. That wait is measured and reported, and is kept out of the
working time `--timeout` limits.

`dsitell` takes `--json`. It has no time limit, since it reads files, and its `--junit` belongs to `health`,
where each function is a test case: `working` and `present` pass, `broken` fails, `absent` passes unless
`--fail-on-absent` is given, and `not examined` and `assumed` are reported as skipped, never as passes. It
belongs to `compare` too, where each class of regression is a test case, and a class that was not named
with `--fail-on` is skipped, never passed.

Every JSON document carries a `schema_version` field, currently `v1`. Every `dsisee` command emits a
capture: A header with the tool, the machine identifier and boot identifier of the clock the times were read
from, the start and end of observation on that clock and the CPU time the instrument used; which transports
the session had; each dissector with its outcome and how long it took; and the records. Each record has the
instrument's arrival time on `CLOCK_MONOTONIC`, and any timestamp the protocol itself gave, labeled with the
clock it came from. Most commands add a `summary` object beside the records. Two captures can only be
compared by time when their machine and boot identifiers match.

When a command fails in JSON mode, the message goes to standard error and standard output carries a JSON
object: `{"schema_version": "v1", "error": {"kind": ..., "message": ...}}`. For `dsisee` and `dsido` the kind
is one of `not_available` (the thing asked for is not on this machine), `refused` (it is there and declined,
for example a dialog that was declined), `failed` or `timed_out`. For `dsitell` it is one of `unreadable`,
`not_a_capture`, `unknown_schema_version`, `clock_mismatch`, `output` or `usage`.

Exit codes of `dsisee` and `dsido`: 0 when the command ran, 1 when it failed, 2 when a time limit ran out or
the command line could not be parsed.

A command that connects to the Wayland display gives the compositor 10 seconds for each round trip it sets
itself up with. A round trip the compositor does not answer is recorded as `round_trip_unanswered`, and the
command reports it as `timed_out` and exits 2, so a compositor that stops answering cannot hold a command.

Exit codes of `dsitell`: 0 when the command ran and, for `health`, no examined function is broken, and for
`compare`, no class named with `--fail-on` has a regression; 1 when `health` found a broken function, or an
absent one with `--fail-on-absent`, when `loop` or `clipboard` did not close, or when `compare` found a
regression it was told to fail on; 2 when a file is not a capture, has a schema version this build does not
read, cannot be read or written, when captures cannot be combined, or when the command line could not be
parsed.

All three stop quietly with status 141 when the reader of their standard output closes the pipe, as `| head`
does.

Reference pages:

| Page | What it covers |
|---|---|
| `docs/reference/capture-format.md` | Every field of a capture and of a record, each clock, and each dissector's record members |
| `docs/reference/findings.md` | The catalog of findings, generated from the code |
| `docs/reference/json-output.md` | The JSON document of each command |
| `docs/reference/exit-codes.md` | The exit codes, and the JUnit mapping |

Records hold what the machine said, so they hold private details: `session logind` has user names, user ids
and session ids; `pipewire diagnose` has the user name, the host name and process ids; `wayland diagnose`
has a process id and a program path; `observe` has all of them and the host name. Review a capture before
sharing it, or share what `dsitell bundle` makes of it.

## Building

```bash
cargo build --release
```

Requires Rust 1.89 or later (edition 2024). The three programs are written to `target/release/`.

The repository is a Cargo workspace of two packages: This one, and `crates/lamco-dmabuf-read`, the helper
that maps a DMA-BUF. A cargo command run at the top with no `-p` and no `--workspace` builds this
package, which pulls the helper in only with the `pipewire` feature. `cargo test -p lamco-dmabuf-read`
runs the helper's own tests, which need no system library.

| Feature | Default | What it adds | What it brings in |
|---|---|---|---|
| `eis` | yes | `dsisee eis probe`, `dsisee eis observe`, `dsisee input capture`, `dsido eis inject`, `dsido input-capture enable` | `reis`, `ashpd` |
| `capture` | no | `dsisee capture probe`, `dsisee capture observe`, and the screen cast dissector of `observe` | `wayland-protocols`, `wayland-protocols-wlr`, `tempfile`, `ashpd` |
| `input` | no | `dsido wlr inject` and `dsisee input witness` | `wayland-protocols`, `wayland-protocols-wlr`, `wayland-protocols-misc`, `tempfile` |
| `kernel` | no | `dsido kernel inject` and the `dsido-uinput` helper | `evdev` |
| `clipboard` | no | `dsisee clipboard observe`, `dsido clipboard set`, and the data-control dissectors of `observe` and `clipboard routes`. The portal route also needs `eis` | `wayland-protocols`, `wayland-protocols-wlr` |
| `outputs` | no | `dsido output set`, and the wl_output, wlr-output-management and kde_output_device_v2 dissectors of `dsisee output observe` and `observe` | `wayland-protocols`, `wayland-protocols-wlr`, `wayland-protocols-plasma`, `wayland-scanner` and `bitflags` (the last two generate and carry the types of the two definitions under `protocols/`, KWin's output devices and its output management, and both were in the tree already) |
| `pipewire` | no | The PipeWire client: It reads a screen cast's stream, for `capture observe`, `capture probe` and `observe` on GNOME and KDE, and it is what `dsisee audio stream` listens with and `dsido audio play` plays with. It turns on `capture` | `pipewire` (which links the system's libpipewire-0.3), and `lamco-dmabuf-read`, the helper crate of this repository, whose one dependency is `rustix` with its `mm` and `fs` features |
| `dmabuf` | no | `--buffers dmabuf` of `capture probe` and `capture observe`: DMA-BUF client buffers on ext-image-copy-capture-v1, allocated through libgbm and handed over through `zwp_linux_dmabuf_v1`. It turns on `capture`. Without it the option is there and `dmabuf` ends as not available | `gbm` 0.18 without its default features (which links the system's libgbm, through `gbm-sys` and its stored bindings, and brings `drm-fourcc`). A buffer is read for `--read-markers` through libgbm's own mapping, so the helper crate is not brought in |
| `portable` | no | Every feature that needs no system library: `eis`, `capture`, `input`, `kernel`, `clipboard` and `outputs`. The set for a static build that can be copied to any machine | |
| `full` | no | Everything: `portable`, `pipewire` and `dmabuf` | |

```bash
cargo build --release --features portable        # everything that links no system library
cargo build --release --features full            # and the PipeWire streams and libgbm; needs both
cargo build --release --no-default-features      # no libei connection, no capture protocol
```

`portable` is everything that still builds as a static program, and `full` adds the two features that
cannot, `pipewire` and `dmabuf`. A `portable` build opens the screen cast session and records each stream as not read,
with the reason, which names the feature. Its `dsisee audio stream` and `dsido audio play` take their
arguments and end as not available, with exit code 1 and a message that names the feature. These two are
the commands that are in a build whose feature is off; every other command of a feature that is off is
absent from the command line and from the help.

With no feature `dsisee` still has the portal, PipeWire, compositor, protocol, session, `input routes`,
`clipboard routes`, `output observe` (the two D-Bus interfaces), `audio observe`, `observe` and `check`
commands, and `dsido` has `audio play` alone, which ends as not available there. `dsitell` is the same in
every build: It reads a capture taken by any build, whatever features its own was compiled with.

No feature but `pipewire` and `dmabuf` links a system library, so every combination without them builds
as a static program, for example `cargo build --release --features portable --target x86_64-unknown-linux-musl`.

The `pipewire` feature is different. It links libpipewire-0.3, which is a shared library, so a build with
it is dynamically linked and runs only where that library is installed. Building it needs the library's
development files (`libpipewire-0.3-dev` on Debian, which brings the SPA headers), `pkg-config`, and
libclang, because the bindings are generated from the headers at build time. It has been built and its
tests run against libpipewire 1.4.2. It does not build against libpipewire 0.3.65, which Debian 12 has:
The bindings name a constant that release does not have. The oldest release it builds against has not
been found. A build against 1.4.2 has run with PipeWire 1.0.5, on Sway 1.9, and with 1.6.0, on KDE Plasma
6.8.2, both on 2026-11-27. Nothing older than 1.0.5 has been tried, so the oldest it runs with has not
been found either.
PipeWire 1.6.12 is the current upstream release and has not been tried. The tables of SPA identifiers in
`src/dissect/capture/spa_pod.rs` were checked against the headers of PipeWire 1.4.2, and a test in the
`pipewire` build compares the parameters the client sends with what libspa reads them as.

The `dmabuf` feature links libgbm, a shared library of Mesa, so a build with it runs only where libgbm is
installed. Building it needs libgbm's development files (`libgbm-dev` on Debian); the `gbm-sys` bindings
are stored in the crate, so it needs no libclang of its own. It has been built and its tests run against
libgbm of Mesa 25.0.7 (Debian 13). Debian has `rust-gbm` 0.18.0.

## What it calls and connects to

Other programs, run when a command needs them. Each is optional: A program that is not installed is
reported as not available, which is different from one that ran and failed.

| Program | Used by | Package it usually comes in |
|---|---|---|
| `pw-dump` | `pipewire diagnose`, `audio observe`, `observe`, `check` | PipeWire's tools |
| `pw-profiler` | `pipewire probe`, `audio observe`, `observe`, `check` | PipeWire's tools. It has to have the `-J` option; PipeWire 1.0.5 does not, and is reported as not available |
| `gnome-shell`, `kwin_wayland`, `swaymsg`, `sway`, `hyprctl`, `Hyprland`, `niri`, `wayfire`, `cosmic-comp`, `labwc` | `wayland diagnose`, `eis diagnose`, `observe`, `check`: The version of whichever compositor is running | the compositor itself |
| `pkg-config` | `eis diagnose`, `observe`, `check`: The libei development package version | pkg-config, with libei's development files |

`dsido kernel inject` starts the helper `dsido-uinput`, and with `--elevate-with <program>` that program.

`dsitell` calls no program and connects to nothing.

Interfaces it connects to directly: The D-Bus session bus (the portal, bus name ownership, and the
display configuration of GNOME and KDE, each called only when its name has an owner), the D-Bus
system bus (systemd-logind: The sessions `session logind` lists, the instrument's own session, whose
properties and signals every command that records for a window follows, and the `Inhibit` call of `dsido
session inhibit`), the session bus name `org.freedesktop.ScreenSaver` (that command's `Inhibit` and
`UnInhibit`, and nothing else), libei through the RemoteDesktop portal's `ConnectToEIS`, the InputCapture
portal, the portal's Clipboard interface, the kernel's `/dev/uinput` (the helper only), and the Wayland
display, whose registry it reads itself and on which `dsido wlr inject` creates virtual devices, `dsisee
input witness` a window, the clipboard commands a data-control device and source, and `dsido output set`
an output configuration, through wlr-output-management or KWin's kde_output_management_v2. On GNOME
`dsido output set` calls `ApplyMonitorsConfig` of `org.gnome.Mutter.DisplayConfig` on the session bus.
The portal route of the capture commands, asked for a virtual monitor, opens a second Wayland connection
that binds each `wl_output` and listens. A command that records for a window opens one more, which binds
`zwlr_output_power_manager_v1` where it is advertised, asks for each output's power object and listens;
it never sets an output's power. With `--buffers dmabuf` the capture commands bind `zwp_linux_dmabuf_v1`
on their Wayland connection, read `/dev/dri` (the device number of each node) and `/sys/dev/char` (which
device a node belongs to), open one render node read and write, and allocate on it through libgbm. In a build with the `pipewire` feature it is also a PipeWire client: Of the
connection the ScreenCast portal hands out, on which it reads a screen cast's stream, and of the session's
own PipeWire daemon, on which `dsisee audio stream` makes a capture stream on a sink's monitor and `dsido
audio play` a playback stream. It no longer runs `wayland-info`. These are `dsisee` and `dsido`
only.

## Source layout

```
src/
  lib.rs            declares every module; the public items are the three run_cli() functions and,
                    with the kernel feature, uinput_helper::run
  bin/              dsisee.rs, dsido.rs, dsitell.rs, dsido-uinput.rs: thin entry points
  uinput_helper.rs  the dsido-uinput helper, whole: The one piece that opens /dev/uinput
  dsisee.rs         the watching application: its command line, registry and dispatch
  dsido.rs          the driving application
  dsitell.rs        the analyzing application
  cli.rs            what dsisee and dsido share: the global flags, time limits and exit codes
  help_core.rs      the CommandDoc registry type, the help formatters and the help command
  help.rs           the categories the commands are grouped by, and their order
  fault.rs          how a command or a dissector fell short: not available, refused, failed, timed out
  record.rs         the record: one observation, verbatim, with its provenance
  capture.rs        the capture: its envelope, each dissector's outcome, and reading one from a file
  capture_stream.rs a capture written line by line while a long run is taken, and read back,
                    whole or one record at a time
  spill.rs          where a long run's records go while it is still running
  soak.rs           a long run: Its flags, the plan of its stream, the machine's state from /proc
  timing.rs         clock identity, stamps, measured durations, distributions, the wait for a person
  environment.rs    reads which transports this session has
  dissector.rs      the Dissector trait, and the one way a capture is taken
  observe.rs        runs every dissector that may run into one capture
  bundle.rs         the redacted copy of a capture, and of a set of captures redacted as one
  address_shape.rs  the shapes the redaction tells a MAC, an IPv4, an IPv6 and a mail address by
  report.rs         versioned JSON and JUnit output
  fingerprint.rs    the SHA-256 of content a capture does not keep, and of each file of a
                    publishable set
  screen_marker.rs  the frame counter a window draws as a block of cells, and the reader that
                    finds it in a captured buffer
  transport/        the only code that touches the system: wayland, dbus, pipewire, program, host,
                    portal_session, remote_desktop, screen_cast, screen_cast_stream, input_capture,
                    portal_clipboard, audio_stream, restore_token (a portal session's restore
                    token and the file it is kept in), machine (three files of /proc, and the
                    notes a running load and a held inhibitor leave), logind (the instrument's
                    own session, its signals, and an inhibitor lock), screen_saver (the session
                    bus name a desktop's idle handling is asked through), render_node (the
                    node of the device number a capture session names), gbm_buffer (a DMA-BUF
                    allocated through libgbm, and read back through libgbm's own mapping),
                    dmabuf_rows (the one caller of the helper crate, for the screen cast's stream).
                    Each reports a fault as not available, refused, failed or timed out
  dissect/          one module per protocol, grouped by function:
                    capture/ (ext_image_copy, pipewire_graph, pipewire_profiler; marker_read, what
                    a capture route reads of a buffer's pixels and all it keeps of them;
                    buffer_kind and dmabuf_buffer, the kind of buffer a frame is copied into and
                    the pure half of a DMA-BUF the instrument makes;
                    output_watch, the wl_output globals that come and go beside a session that
                    asked for a virtual monitor)
                    input/ (eis, libei_install, kernel_input, input_capture, routes; witness, the
                    window that records what reaches it, and that dsido animates)
                    protocols/ (wayland_registry, portal)
                    session/ (logind, compositor, remote_desktop_interface; session_watch,
                    the display session followed beside a command that records, and
                    output_power, the outputs' power followed with it)
                    clipboard/ (data_control, portal_clipboard, content, route, routes)
                    output/ (wayland_outputs, wlr_output_management, display_config, observe;
                    mutter_monitors_config and kde_output_management, the drivers that change
                    an output on GNOME and on KWin)
                    audio/ (the audio observe command; stream, the command that listens on a
                    sink's monitor; marker, the sound that is played and looked for; stream_members,
                    what an audio stream's events and buffers are as records)
  lens/             interpretations that read records: health, findings (the catalog), timing_report,
                    protocol_classes, intervals, cycle_timing, frame_timing, eis_lifecycle,
                    eis_assumption (the built-in table, labeled), injection (what dsido sent),
                    closed_loop (a step paired with the event a witness saw), clipboard (what was
                    watched and set, and the two paired), outputs (each output as each interface
                    describes it, and what a change took), audio (the audio part of the graph),
                    audio_loop (what the two audio streams recorded, and the two paired),
                    desktop (which compositor a capture names), compare (two captures side by
                    side, and which differences are regressions), matrix (several captures as
                    columns), replay (a capture read again by this build) and
                    remote_desktop_interface (what is exported of the draft interface, and where
                    that differs from the draft as it was read), glass (a marked frame paired
                    with the captured buffer that shows it), restore_token (what a session did
                    with a restore token, and whether its dialog is judged to have been shown)
                    virtual_monitor (a virtual monitor that was asked for, and the output
                    that appeared for it) and session_state (the spans in which a capture's
                    session was locked or idle, and the idle inhibitors that were held)
  drive/            actions that change the machine: vocabulary (the actions, the steps and the
                    one key table), layout_tables (the keys of four keyboard layouts, generated by
                    scripts/make-layout-tables.py), injection (what the routes share), eis_inject, wlr_inject,
                    kernel_inject and kernel_protocol (what dsido and its helper say to each other),
                    replay (the action of an injection capture, read back to be sent again),
                    clipboard_set, output_set, screen_animate, audio_play, load and
                    session_inhibit (the idle inhibitors of logind and of the session's screen
                    saver service, taken, held and given back)
crates/
  lamco-dmabuf-read/  the helper that maps a DMA-BUF read-only and copies rows out of it: The one crate
                    with unsafe code, a package of its own, in a build with the pipewire feature
tests/fixtures/     inputs for the unit tests: a pw-dump, a profiler stream, portal descriptors and
                    introspection, a registry, and each compositor's version output
  captures/         whole captures: a wlroots desktop, GNOME, KDE, a machine with no Wayland session,
                    one with no portal, one where dissectors failed, one for the redaction test,
                    Sway and GNOME with their clipboard, outputs and audio, what dsido wrote
                    for a clipboard set and an output change, a pair for `dsitell compare`:
                    one Sway desktop before and after an upgrade, the two captures of an
                    audio loop, the five of the two input-to-pixels measurements, a remote
                    desktop session with a virtual monitor taken through the dialog and again
                    with its restore token, and what dsido wrote for an output change on GNOME
                    and on KWin, a screen cast of linear DMA-BUFs read through the helper, and
                    long runs as streams, through wlr-screencopy and through the portal route.
                    scripts/make-capture-fixtures.py writes them
```

`dsitell` is built from `capture`, `record`, `timing`, `bundle`, `fingerprint`, `report`, `help` and `lens/`
only. A test
walks its imports and fails if it reaches a transport, a dissector or anything else that touches the system.

`docs/reference/` holds the capture format, the findings catalog, the JSON
output of each command, the exit codes, and where the display configuration interfaces of GNOME and KWin
were read (`display-configuration.md`). `protocols/` holds the two Wayland protocol definitions no crate
has at the version needed, each with its source and license.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

Copyright (c) 2025-2026 Lamco Development LLC.
