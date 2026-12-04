# Mirrored sources

Six source files of this repository are mirrored into a second toolkit, lamco-dbus-tools, which records
D-Bus and writes its captures in this toolkit's capture format. This repository is the canonical source.
The other repository copies each file whole from a named commit here and never edits its copy.

This page says which files they are, what has to stay true of them, and what in them is still about the
desktop. `tests/mirrored_sources.rs` holds the files to it and holds this page to the test's own lists.

## The files

| File | What it is |
|---|---|
| `src/record.rs` | The `Record` and the `Native` value tree |
| `src/timing.rs` | Clocks, stamps, the clock's identity, measured durations and distributions |
| `src/capture.rs` | The `Capture` envelope, its header and the reading of a capture file |
| `src/capture_stream.rs` | A capture as lines of JSON, written and read |
| `src/fault.rs` | `Fault` and `FaultKind` |
| `src/help_core.rs` | The help every program shares: `CommandDoc`, `HelpCategory`, the formatters and the `help` command |

`src/help_core.rs` is the shared part of what was `src/help.rs` until 2026-11-28. Its name is settled:
The other repository's script names the file, so it is not renamed.

## The property

A mirrored file may use another mirrored file and nothing else of this crate. In particular:

- No item is behind a build feature. The other crate has none of this crate's features, so an item
  behind one would not exist there. An item that is unused in one of this crate's feature combinations
  is said to be so in `src/lib.rs`, on the module's declaration, and never in the file.
- No path leads to a module that is not in the table above.
- No external crate is named beyond the ones listed below.
- The code names nothing of the desktop, outside the places listed under "What is still about the
  desktop". Comments are not held to this.

**External crates allowed:** `anyhow`, `serde`, `serde_json`, `chrono`, `rustix`, `clap`

`rustix` is used for its `time` feature only, the clocks `timing.rs` reads. `clap` is named by
`help_core.rs` alone, in the function that reads a parser's command tree so that a program's tests can
compare it with the registry; it is compiled for tests only.

Two things a mirrored file takes from the crate around it without a path, which the other crate has to
give it too:

- `print!` and `println!`. This crate declares its own pair in `src/lib.rs`, ahead of every module, and
  `capture.rs` and `help_core.rs` use whichever pair is in scope. In a crate that declares none they are
  the standard ones.
- `env!("CARGO_PKG_VERSION")` in `capture.rs`, in the message that refuses a capture of an unknown
  format version. It is the version of the crate the file is built in.

## How the other repository takes them

Its script, `scripts/mirror-capture-format <this repository> <commit>`, writes each file with `git show
<commit>:src/<file>` and records the file's SHA-256 beside the commit in its own
`docs/reference/mirrored-sources.md`. Run with `--check`, the script fails when a copy differs from the
recorded hash. A change to the capture format, or to the shared help, is therefore made here and
mirrored, and a change here reaches the other toolkit only when someone mirrors a later commit.

Before changing a mirrored file, read it as the other toolkit would: A new member with no default would
refuse that toolkit's stored captures, and a new dependency would not build there.

## What the test holds

`tests/mirrored_sources.rs` reads each file with its comments taken out and fails when a file

1. states a build condition that names a feature (`#[cfg(...)]`, `#[cfg_attr(...)]` or `cfg!(...)`),
2. has a `crate::` path to a module that is not in the table,
3. begins a path with a crate that is not allowed, or
4. says one of the desktop words below in code or in a literal more often than the test lists.

The words are the ones this toolkit's own category labels are made of, the two programs a session's
audio and video graph is read with, and the names of its three programs: `desktop`, `xdg`, `portal`,
`pipewire`, `pw-dump`, `pw-profiler`, `compositor`, `wayland`, `libei`, `inputcapture`, `screencast`,
`screencopy`, `pixel`, `wlr`, `clipboard`, `data-control`, `wl_output`, `kde`, `mutter`, `kscreen`,
`dsisee`, `dsido`, `dsitell`. Each is looked for in lowercase and as a part of a longer word.
`org.freedesktop`, which begins a bus name, is not counted.

That every stored capture still reads is held by `tests/stored_captures.rs`, which has `dsitell` read
each file under `tests/fixtures/captures/`, whole captures and streams.

## What is still about the desktop

These are in the capture format, or read a member of it, and cannot be taken out of the mirrored files
without changing what a stored capture is. They are left as they are, and the test lists each with its
count so that nothing is added beside them.

In `src/timing.rs`:

- `ClockSource::CompositorMonotonic`, written as `compositor_monotonic`, one of the clocks a stamp can
  name.
- `OneClock`, the check that a time the compositor gave and an arrival are on one clock, with the wording
  of its result. A measured duration carries the check as its member `one_clock`.

In `src/capture.rs`:

- `Need::WaylandSocket`, `Need::PwDump` and `Need::PwProfiler`, written as `wayland_socket`, `pw_dump` and
  `pw_profiler` in the member `present` of a capture's environment, with the label of each.
- The members `wayland_display` and `xdg_runtime_dir` of the environment. Both are required members, so a
  capture of another toolkit writes them, as `null` where they mean nothing.
- `PixelReading`, the member `pixel_reading` of a capture's instrument cost, and the two member names it
  is summed from, `marker_read` and `pixel_reading`. The member is optional and absent from a capture
  that read no buffer.
- The members `finding_prefix`, `function`, `transport` and `observability` of a dissector's outcome,
  whose values are each toolkit's own.
- The wording of three labels, which names this toolkit's command-line flags: `Gates::reason_to_skip`
  (`--allow-dialogs`), `CutShortBy::label` (`--timeout`, `--soak-cap`, `--until-file`).

In `src/capture_stream.rs`:

- Nothing of the desktop. The first line's member `soak`, and `Ended::UntilFile` with `CutShortBy::UntilFile`
  beside it, are how this toolkit's long runs are asked for and ended; another toolkit that writes a
  stream fills them with what it was asked.

In `src/help_core.rs`:

- The wording of one gate in `help <command>`, "yes, a person has to approve it on the desktop", which
  the three programs here printed before the file was shared and still print.

`src/record.rs` and `src/fault.rs` name nothing of the desktop. `fault.rs` has `BusError`, the error a
D-Bus peer answered with, which both toolkits use.
