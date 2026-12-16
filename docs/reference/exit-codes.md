# Exit codes

The three tools use a small set of exit codes so that they compose in shell scripts and automated checks.

## A reader that closes the pipe

All three tools stop quietly with status `141` when the program reading their standard output has closed the
pipe, as in `dsitell findings | head`. That is 128 plus the number of `SIGPIPE`, the status a shell reports
for a program the signal ended. Nothing is printed on standard error. A file named with `--out` is written
before anything goes to standard output, so it is complete either way.

## dsisee and dsido

| Code | Meaning |
|---|---|
| `0` | The command ran. |
| `1` | The command failed: What it reads is not there, it was refused, or it went wrong. |
| `2` | A time limit ran out (`--timeout`, or `--dialog-timeout` for a command that opens a permission dialog), or the command line could not be parsed. |
| `130`, `143` | An interrupt (`SIGINT`, which Ctrl-C sends) or a termination signal (`SIGTERM`) ended a command that was recording. Its capture is written first. |

`dsido session inhibit` exits 0 when at least one of its two interfaces gave a lock and it was held for
the time asked, and 1 when neither gave one; its capture is written either way and holds what each
answered. `dsido screen animate --inhibit-idle` does not fail for an inhibitor that could not be taken.
That the session locked all the same changes no exit code: It is the finding `SOAK-006` of `dsitell health`.

A touch that has no touchscreen to go through ends its command with exit code 1, as not available:
`dsido wlr inject touch` always, since that route has no touch protocol, and `dsido eis inject touch`
when the portal's `Start` did not grant the touchscreen or the devices that came announced no
`ei_touchscreen`. With no libei device resumed at all in ten seconds it is a time-out, exit code 2, as for
any other action. A `touch` that is not well formed is a usage error, exit code 2.

`--timeout` limits the command's working time. Two things are not working time and are left out: A wait
for a person to answer a permission dialog, and the window a command was asked to keep open with
`--duration`, up to the length asked for. `dsisee input witness --duration 75` under the default limit of
30 seconds records for its 75 seconds; the limit applies to what the command does before and after.

## A command that is ended while it records

Every command that records for a window, runs several dissectors or drives the machine writes its capture
also when it is ended from outside: `dsisee observe`, `check`, `portal probe`, `pipewire probe`, `eis probe`,
`eis observe`, `input witness`, `input capture`, `capture probe`, `capture observe`, `clipboard observe`,
`output observe`, `audio observe` and `audio stream`, and every `dsido` command. `dsido output set` is ended the same way
and still applies the output's prior state before it returns: The limit or the signal ends the time the
change is held, and the restoring configuration is part of what the driver hands back. Putting the state
back does not depend on the three seconds below: A test or an apply whose answer is still awaited is given
up at once, the restoring request is written before anything else is waited for, and its answer is waited
for two seconds at most. When that answer has not come, the capture says so in `state_after` (`restored`
false, with no answer to the configuration whose `purpose` is `restore`), which is the finding `OUT-004`,
and the exit code is the one the limit or the signal gives, never `0`. When `--timeout` runs out, or `SIGINT` or `SIGTERM` arrives, the dissector that is running is
asked to stop and has three seconds to hand back what it recorded. The capture is then written, to `--out`
and in JSON mode to standard output, with that dissector marked `cut_short_by` (`command_time_limit`,
`interrupted` or `terminated`), and the command exits `2` for the time limit, `130` for an interrupt and
`143` for a termination signal. With `--json` the capture is the only document on standard output: No
error object follows it. A dissector that hands nothing back in those three seconds is listed as
`timed_out` with no records. A command that reads once and is done (`portal diagnose` and the like) has
nothing to write and is ended where it stands, by the limit with exit code `2` and by a signal as any
program is.

A `dsido` action that is not well formed (a key with no name, a `move` with neither `--at` nor `--by`, a
position outside `--extent`) is a command line that could not be parsed, and exits `2` before anything is
opened. A `dsido` injection that fell short exits `1`, or `2` for a time limit, after writing its capture
with the injector's outcome in it and the records of what it had done until then.

`dsisee audio stream` exits `1`, after writing its capture, when the stream was connected and no buffer
arrived on it, and when `--expect` named more markers than were heard. `dsido audio play` exits `1`, after
writing its capture, when its stream failed or the graph did not ask for the buffers of the whole run. In a
build without the `pipewire` feature both exit `1` as not available, with a message that names the feature,
and write no capture: Nothing was looked at.

`dsisee observe` and `dsisee check` write their capture even when `--timeout` runs out, and then exit `2`.
The capture holds every dissector that finished. The one that was running is marked `cut_short_by`
`command_time_limit`, with its records when it handed them back and with the status `timed_out` when it
did not, and those whose turn had not come are listed as `timed_out` with the same mark.
With `--json` the capture is the only document on standard output in that case: No error object follows
it, and the reason is on standard error.

Otherwise `dsisee observe` and `dsisee check` exit `0` once they have written the capture, whatever is in it. A
dissector that failed is an outcome in the capture, and a function that `check` reports as broken is a line
in its summary. Neither changes the exit code: `dsisee` reports what it saw and judges nothing. For an exit
code that follows the health summary, write the capture to a file and run `dsitell health` on it.

A command that is the front of a single dissector, such as `dsisee portal diagnose`, exits `1` when that
dissector could not do its work, since it then has no capture to show. One that records for a window and
whose dissector fell short after it had recorded something writes the capture of that, and then exits `1`.

A command that opens a portal session (`eis probe`, `eis observe`, `eis inject`, `input capture`,
`input-capture enable`, the portal route of `capture` and of the two clipboard commands) is one of those from
its first step on: When a step of the session fails, is declined or is not answered, the capture is written
with how the portal was found, each step taken with its two stamps, and the fault as a `session_fault`
record, and the command then exits `1` or `2` as the fault says. A ScreenCast session that `Start` answered
as a success with no stream ends the same way, as `failed`, and `OpenPipeWireRemote` is not called for it.

`dsisee clipboard observe` and `dsido clipboard set` exit `1`, with the kind `not_available`, when no
clipboard route can be taken: The compositor advertises neither data-control protocol and the portal
exports no Clipboard interface, or the portal route is the one that is there and neither `--allow-dialogs`
nor `--route portal` was given. `dsido clipboard set` through the portal exits `1`, as refused, when the
portal starts the session with the clipboard not enabled.

`dsido eis replay`, `dsido wlr replay` and `dsido kernel replay` exit `2` before anything is opened when the
file is not a capture, when the capture holds no injection, or when it holds more than one action.
Otherwise they exit as the route's `inject` does.

`dsido output set` exits `2` before anything is opened when it is given no change or one that is not well
formed. It exits `1`: As `not_available` when the session has none of the three interfaces it changes an
output through, when the route it took has no output of the name given, no such mode or, on GNOME, no
such scale for the mode, and with `--test-only` on KWin, whose protocol has no test; as `refused` when
the desktop answers the test of the change with anything but its word for yes (`succeeded` of
wlr-output-management, a return of Mutter's `verify`), in which case nothing was applied, when KWin
answers the apply itself with `failed`, and on GNOME when the service declares its two methods otherwise
than this build was written to or says a configuration may not be applied; and as `failed` when a
change that was tested was then not taken or the prior state could not be put back. It exits `2` when
the desktop did not answer a configuration within ten seconds. On the two Wayland routes the ten seconds
cover the round trip after an answer too: When the compositor answered the restoring configuration and
then sent nothing more, so that the output's state could not be read again, the command exits `2` and the
capture holds a `round_trip_unanswered` record. On GNOME the state is read again with `GetCurrentState`,
and a restore Mutter took whose state could then not be read ends the command the same way.

A command that opens a portal session exits `2` before anything is opened when `--persist` is given
without `--restore-token`, or when `--restore-token` names a file that holds no token and `--persist` asks
for none: Nothing could be sent or kept. The capture commands exit `1` when `--persist`, `--restore-token`
or `--session` is given and the route is not the portal's. A token the portal issued that could not be
written to its file does not change the exit code; the capture's `restore_token_issued` record says so.

Every command that connects to the Wayland display gives the compositor ten seconds for each round trip it
sets itself up with. A round trip that is not answered ends the dissector, driver or injector as
`timed_out`, after a `round_trip_unanswered` record where the client had begun to record, and a command
whose one job that was (`capture probe`, `capture observe`, `input witness`, `clipboard observe`,
`clipboard set`, `output observe`, `wlr inject`, `wlr replay`) exits `2`. For `dsido wlr inject` an
unanswered round trip after the steps means the steps were written and nothing shows the compositor read
them.

`dsisee capture probe` and `dsisee capture observe` exit `1`, with the kind `not_available`, when no
capture route can be taken: No Wayland capture protocol is advertised and the portal exports no ScreenCast,
or the portal route is the one that is there and neither `--allow-dialogs` nor `--route portal` was given,
since that route shows a permission dialog. In a build without the `pipewire` feature, `capture probe`
also exits `1` whenever its route is the portal: Timing frames needs the PipeWire stream to be read, and
such a build has no PipeWire client. It says so before any dialog is opened. In a build with the feature it
exits `1` through the portal route when no buffer arrived in the duration. Through the portal route, a declined dialog is `refused` and exits `1`, and
one that is not answered within `--dialog-timeout` is `timed_out` and exits `2`.

With `--json`, a failure also prints an object on standard output:

```json
{ "schema_version": "v1", "error": { "kind": "not_available", "message": "..." } }
```

The kind is `not_available`, `refused`, `failed` or `timed_out`. When a D-Bus peer answered a call with an
error, the object also has `bus_error`, with the error's `name` (for example
`org.freedesktop.DBus.Error.Failed`) and the `message` the peer sent with it, which is absent when the reply
carried none. The same name and message are in `message`.

### A long run that its file ended

A run with `--soak` ends itself when its file reaches the size given with `--soak-cap`, or when the file can
no longer be written. The closing line of the stream is written, the dissector is marked `cut_short_by`
`size_cap` or `write_failed`, the command says which on standard error, and the exit code is 1: The run did
not last the time it was asked for. A run that lasted it exits 0. A run that the time limit or a signal ended
exits as any command that records does, with 2, 130 or 143, and its stream is closed first. A run that is
killed outright (`SIGKILL`, a crash) writes no closing line and has no exit code of its own.

`dsido <route> inject --wait-witness <duration>` exits 1 when no witness window said it had the
keyboard focus before the wait ended: Nothing was sent, and the capture holds the wait.

`dsisee capture observe --until-file <path>` ends when something appears at the path, with or without
`--soak`. That is the run ending as it was asked to: The dissector is marked `cut_short_by` `until_file`,
a stream's closing line says `ended` `until_file`, and the exit code is 0. Something at the path when the
command starts exits 1 before anything is opened.

`--soak` without `--out` exits 1 before anything is opened. `capture observe` takes `--soak` on every
capture route, the portal route among them.

## dsitell

`dsitell` reads capture files and touches nothing else, so its codes are about the capture and the files.

| Code | Meaning |
|---|---|
| `0` | The command ran. For `health`: No examined function is broken. For `loop`: Every injected step a window can see was seen by the witness. For `clipboard`: The content that was set came back whole to the watcher. For `audio`: Every marker that was played was heard on the monitor. For `compare`: No class named with `--fail-on` has a regression, which is always so when none is named. |
| `1` | `health`: An examined function is broken, or absent when `--fail-on-absent` was given. `loop`: A step was not seen, or the injection holds no step a window can see. `clipboard`: No read of the watcher is the content that was set. `audio`: A marker that was played was not heard, or none was played. `compare`: The candidate regresses in a class named with `--fail-on`. |
| `2` | A file is not a capture, has a schema version this build does not read, could not be read, or an output file could not be written; captures given to `timing` could not be combined; `findings` was asked for an identifier that is not in the catalog; `scrub` found no capture or would overwrite a file; or the command line could not be parsed. |

### health

The exit code follows the states of the functions, and only those that were examined:

| State | Exit code | With `--fail-on-absent` |
|---|---|---|
| `working`, `present` | `0` | `0` |
| `absent` | `0` | `1` |
| `broken` | `1` | `1` |
| `not_examined`, `tried_failed`, `assumed` | `0` | `0` |

A function that was not examined, or whose only basis is the built-in table, never makes the command fail
and is never counted as passing either: It is reported, and in a JUnit report it is a skipped case. Findings
do not set the exit code. A `problem` finding on a route does not fail the command while the function it
belongs to has another route that is there.

`absent` is not a failure by default because what a desktop does not have is often its design. GNOME and KDE
advertise no capture protocol and capture through the portal; a wlroots desktop has no RemoteDesktop portal
and takes input through its virtual input protocols. A portal that nobody has called yet is not `absent`:
Its name has no owner and D-Bus lists it as activatable, so the portal and every route through it are
`not examined`, and `--fail-on-absent` does not fail on them. Take the capture with `--wake-portal` to have
them examined. Give `--fail-on-absent` in an automated check of a machine that is meant to have every
function:

```bash
dsisee observe --out capture.json
dsitell health --fail-on-absent --junit health.xml capture.json || exit 1
```

Given several captures, `health` exits `1` when any of them has a failing function.

### loop

`loop` exits `0` when every step a window can see was paired with an event of the witness, and `1` when one
was not: The loop did not close, which is what the command is asked. It exits `2`, having paired nothing,
when the two captures do not name the same machine identifier and boot identifier, when either lacks one,
when the first holds no injection, or when the second holds no witness records.

### glass

`glass` exits `0` when every frame that was to be captured was. With two captures, the animation form: At
least one frame was shown by a captured buffer, and every frame the compositor said it presented, between
the first and the last of those, was shown by a buffer that was decoded. With three, the input form: Every
step a window can see was seen by the witness, answered with a frame that carries a marker, and that frame
was shown by a captured buffer. It exits `1` otherwise: A presented frame was dropped by the capture route
or is in doubt beside a buffer that was not decoded, no frame was captured at all, or a step did not reach
the pixels. It exits `2`, having paired nothing, when the captures do not name the same machine identifier
and boot identifier, when one lacks either, when a capture is not of the kind its place asks for (an
animation or an injection first, a witness taken with `--markers` second of three, a capture taken with
`--read-markers` last), or when the last capture read markers through more than one capture route.

### clipboard

`clipboard` exits `0` when at least one read of the watcher, of the same selection and ended after the set,
is whole and has the fingerprint of the content that was set, and `1` when none has. It exits `2`, having
paired nothing, when the two captures do not name the same machine identifier and boot identifier, when
either lacks one, when the first holds no clipboard set, or when the second holds no clipboard watcher
records.

### audio

`audio` exits `0` when every marker the driver played is paired with a marker the watcher heard, and `1`
when one is not or when the driver's capture holds no marker played. A marker heard is paired with a marker
played when its first frame arrived at or after the time the marker's buffer was handed to the graph, and
before the next marker's was. It exits `2`, having paired nothing, when the two captures do not name the
same machine identifier and boot identifier, when either lacks one, when the first holds no record of the
stream that plays the marker, or when the second holds none of a stream on a sink's monitor.

### compare

`compare <baseline> <candidate>` exits `0` when the comparison was made and no class named with `--fail-on`
has a regression. Differences alone never change the exit code: Without `--fail-on` it is `0` whatever
differs. It exits `1` when a named class has a regression. The classes are `findings`, `health`, `coverage`,
`interfaces` and `timing`, and `all` names every one; what counts in each is in the command's help and in
the README. It exits `2` for a file that is not a capture or is in a format version this build does not
read, and for a `--timing-threshold` that is not a number of 0 or more.

Two captures of different machines or boots are compared and the exit code says nothing about that: Each
timing figure is a length measured inside one capture, and the report says where the two came from.

### The JUnit report of `dsitell compare`

`dsitell compare --junit <file>` writes one test case per class of regression, five in all.

| The class | Test case |
|---|---|
| Was named with `--fail-on` and has a regression | Failed, with each regression in the message |
| Was named with `--fail-on` and has none | Passed |
| Was not named with `--fail-on` | Skipped, with how many regressions were found and which |
| Had nothing to compare (no interface section both captures looked at; no timing figure both have with enough values) | Skipped, whether or not it was named |

A class that was not asked for, or that had nothing under it, is never reported as a pass.

### matrix, replay, scrub

`matrix` and `replay` exit `0` when they wrote their output and `2` for a file that is not a capture or is
in a format version this build does not read. Neither has a failing verdict: A matrix sets captures side by
side, and a replay that reads a capture otherwise than a stored reading did says so and exits `0`. `replay
--out` with more than one capture exits `2`.

`scrub` exits `0` when every redacted copy and `MANIFEST.json` were written. It exits `2`, having written
nothing, when the directory cannot be read or holds no capture, when `--out` names the directory the
captures are in, when a file it would write is already there, or when two captures would be written under
one name, as `a.json` and `a.jsonl` would be. A `.json` or `.jsonl` file is taken when its content is a
capture, one document or a stream. A file of the directory that is not a capture does not change the exit
code; it is listed as not taken, with the reason.

### timing, bundle, findings

These exit `0` when they wrote their output and `2` otherwise. `timing` exits `2`, with the reason, when it
is given captures whose machine identifiers or boot identifiers differ, or one that lacks either: It does
not pool times read from different clocks.

`timing --series` exits 2 for a name that is no figure that can be followed, for more than one capture, and
for `--bucket 0`. A capture that holds no length of the figure is no error: The report says so, and the exit
code is 0.

### Errors in JSON mode

With `--json`, an exit code of `2` also prints an object on standard output:

```json
{ "schema_version": "v1", "error": { "kind": "not_a_capture", "message": "..." } }
```

| `kind` | Meaning |
|---|---|
| `unreadable` | The file could not be opened or read, or there is no such file. |
| `not_a_capture` | The file was read and is not a capture: Empty, JSON that ends before the document does, not JSON, not an object, or without the members a capture has. |
| `unknown_schema_version` | It is a capture in a format version this build does not read. |
| `clock_mismatch` | `timing` was given captures that cannot be combined. |
| `output` | An output file, or standard output, could not be written. |
| `usage` | `findings` or `help` was asked for a name that does not exist, no capture was named and standard input is a terminal, `loop`, `clipboard` or `audio` was given captures that are not its two kinds, `replay --out` was given several captures, or `scrub` has no capture to write or nowhere it may write. |

A command line that cannot be parsed is reported by the argument parser on standard error, with no JSON
object.

Three of these cases are what a reader finds of a capture whose command has not ended, and the message
says which one it is. A capture is written whole when its command ends, which with `--duration` is after
the time asked for, so until then its file is not there, or is empty where a shell made it for the
command's output, or for the moment of the writing holds the first part of the document. Only a capture
taken with `--soak` is written as it goes. The message says what is true of the file and when a capture
comes to be at its path. It does not say that a command is running, which `dsitell` cannot know. The
exit code is `2` in each case, and the kinds are the two above.

## The JUnit report of `dsitell health`

`dsitell health --junit <file>` writes one test case per function. With more than one capture, each case is
named after its capture too.

| State | Test case |
|---|---|
| `working`, `present` | Passed |
| `absent` | Passed, or failed with `--fail-on-absent` |
| `broken` | Failed |
| `not_examined`, `tried_failed`, `assumed` | Skipped, with the reason as its message |

`dsisee --junit <file>` and `dsido --junit <file>` write one test case for the command, which fails when the
command does.
