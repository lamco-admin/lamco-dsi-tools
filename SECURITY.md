# Security policy

## Reporting a vulnerability

Report a vulnerability privately, in one of two ways:

- GitHub's private vulnerability reporting on the public repository: Open the **Security** tab of
  <https://github.com/lamco-admin/lamco-dsi-tools>, then **Report a vulnerability**.
- By email to **office@lamco.io**.

Do not open a public issue for it, and do not attach an unredacted capture to anything public.

A useful report says which version it is about (`dsisee --version`), how the programs were built or
where they were downloaded from, what you did, and what happened. If the problem is that a redacted
file still holds a private value, say which kind of value it is and where in the file it stands, and
leave the value itself out of the report.

Reporters are credited in the release notes of the release that holds the fix, unless they ask not to
be.

The latest release is the one that gets fixes. There are no maintained older release lines.

## What is in scope

Any defect of the programs `dsisee`, `dsido`, `dsitell` and `dsido-uinput`, or of the helper crate
`lamco-dmabuf-read`, that lets someone do what they could not do without the toolkit, or that makes
public what the toolkit said it would keep back. Two parts deserve the most attention, and both are
described below as the code stands: The uinput helper, and the redaction.

Also in scope:

- `dsitell` reads capture files that other people wrote. A file that makes it do anything other than
  read the file and report on it is a vulnerability.
- `lamco-dmabuf-read` is the one place in the repository with `unsafe` code. It maps a DMA-BUF
  read-only and copies rows out of it. Its module documentation lists each system call it makes and
  what it leaves unchecked.
- A capture that holds what the documentation says no capture holds: A pixel of the screen, a sample
  of sound, the text of a restore token, or the content of a clipboard selection that was not asked
  for with `--keep-content`.
- A capture from whose figures of a buffer's rows any part of an image can be rebuilt. With
  `--read-markers`, a buffer in which no marker was decoded has a `rows_held`: How many pixels were
  searched and how many were zero, the one value every pixel had where they all had one, how many
  distinct values there were up to 256, the smallest and largest byte in each of the four places of
  a pixel, and how many rows were the first row again. None of them can rebuild the image: None
  belongs to a place in the buffer, none is a value of one row or one column, and none says how
  often a value other than zero stood there. There is no position, no histogram and no value of a
  row. A value is kept only where every pixel had it, which is one color and not an image.
  `docs/reference/capture-format.md` lists each figure.

Not in scope:

- That `dsido` injects input, replaces the clipboard, changes an output or plays a sound. Changing
  the machine is its purpose, each command says so in its help under its gates, and it does only
  what the desktop lets the user who runs it do.
- Defects of a compositor, a portal, PipeWire, libei or the kernel that the toolkit makes visible.
  Report those to their projects. A capture that shows the defect is a good attachment for such a
  report, once it has been redacted and read.

## The uinput helper, `dsido-uinput`

`dsido kernel inject` and `dsido kernel replay` send input through a kernel uinput device.
`dsido-uinput` is the program that creates the device, and the only program of the toolkit that opens
`/dev/uinput`. It is separate so that it is the only one that may ever need more rights than the user
has. `dsido` never raises its own rights and never asks for a password.

A uinput device is an input device of the whole machine. What is written to it reaches every program
that reads input devices, whatever session the helper was started from. Whoever may run the helper
with the right to open `/dev/uinput` has a keyboard, a pointer and a touchscreen on that machine.

What the helper does, in order:

1. It takes no arguments. `--help` and `--version` print and exit, and any other argument ends it
   with exit code 2.
2. It reads who it runs as and the owner, group and mode of `/dev/uinput`, and reports them as its
   first line of output, before it decides anything.
3. It refuses to go on when its effective user or group differs from its real one, which is what a
   set-user-ID or set-group-ID installation gives it. It ends with exit code 3 and has opened nothing.
4. Where `/dev/uinput` does not exist it ends as not available, with exit code 4. It loads no kernel
   module.
5. It reads one line of JSON from standard input, the request, and checks it before it opens the
   device. A request that fails a check ends the helper with exit code 2.
6. It opens `/dev/uinput`. The kernel decides whether it may. A refusal is reported with who the
   helper runs as and what the node's owner and mode are. The helper changes no permission.
7. It creates one device, named `dsido virtual input`, with only the capabilities the steps need,
   waits the settle time, writes the steps, waits the second settle time and removes the device.

What a request may hold, and what is refused:

- The request is one line of at most 1,048,576 bytes. The helper reads no further than that, and
  refuses a longer line without parsing it.
- The exchange has a name, `dsido-uinput-v4`. A request that names another is refused. A member the
  request type does not have is refused.
- The steps are those of the vocabulary `dsido` shares across its routes: A key or a button going
  down or up, a relative or an absolute motion, a scroll, a touch point going down, moving or coming
  up, a modifier state, and a pause. Nothing else can be asked for.
- At most 4096 steps. A pause of at most one second. Each settle time at most five seconds.
- A key or button code no higher than the kernel's `KEY_MAX` (0x2ff). A relative motion or a scroll
  of at most 10000. An extent of at most 65535 each way and never zero, and every absolute position
  inside it.
- At most ten touch points, numbered 0 to 9, each held to going down, moving and coming up in that
  order.
- No path, no command and no name is taken from the request. The node is always `/dev/uinput` and
  the device name is fixed.

A request may ask the helper to wait, after the settle, for the line `go` on standard input before
the first step. Any other line, or the end of the input, calls the steps off.

What the helper does not check:

- The refusal of step 3 compares user and group identifiers. It does not look at file capabilities.
  Do not give the helper capabilities through the file system.
- It cannot know which window or session its input will reach. That is the compositor's decision.

### What `--elevate-with` does

Without it, `dsido` starts the helper as the user who ran `dsido`, and the helper works only if that
user may open `/dev/uinput` for writing.

With `--elevate-with <program>`, `dsido` starts `<program>` with one argument, the path of the
helper, and writes the request to its standard input. The program is found the way the shell would
find it and runs as the user. Whatever it asks for (a password, for `sudo`) it asks itself. `dsido`
passes it nothing else and takes no rights from it.

The helper is looked for beside `dsido`, unless `--helper <path>` names it. `dsido` does not examine
the file at that path: With `--elevate-with sudo`, what is at that path is what runs with root's
rights. A rule that lets a user start the helper with more rights and no password gives that user,
and every program that runs as that user, the input devices of the machine.

The toolkit installs nothing, adds no such rule, changes no permission of `/dev/uinput` and loads no
kernel module.

## Who can read a capture file

A capture as it was taken holds what the machine said: Login names, identifiers, paths, the state of the
session and what was asked for. `dsisee` and `dsido` create the file `--out` names, the stream file of a
run with `--soak` and the file `dsitell replay --out` names with mode 0600, readable and writable by
their owner only, whatever the umask is. The mode is given when the file is created, so the file is never
readable by anyone else, not even for the moment between its creation and a later change of mode, and the
umask can only take bits from it. A file that exists already keeps the mode it has, because the mode applies
on creation only: Writing over a file somebody made on purpose changes who can read it no more than it did
before. A capture file an earlier build wrote has the mode that build gave it, and `chmod 600` changes it.

The two commands that write a copy to be passed on, `dsitell bundle` and `dsitell scrub`, create their files
with the ordinary mode on purpose. A redacted copy is meant to be attached to a report, and what it holds
is described below. A file a command wrote to a directory that other users can reach is a matter for the
directory's own mode. The restore token file (`--restore-token`) is mode 0600, as it was.

## Redaction: `dsitell bundle` and `dsitell scrub`

A capture holds what the machine said, so it holds private details: Login names, user and session
identifiers, the host name, the machine identifier, home directory paths and more. `dsitell bundle`
writes a redacted copy of one capture, and `dsitell scrub` redacts a directory of captures as one
set. They are what make a capture fit to attach to a public report, so a value that gets past them
is a vulnerability, and we want to hear of it privately.

What is replaced with a placeholder:

- Login names
- User identifiers and group identifiers
- Host names
- The machine identifier
- Home directory paths
- Login session identifiers
- Bus unique names
- The identifier `KWin` gives an output
- MAC addresses, IPv4 addresses, IPv6 addresses and mail addresses
- The titles of the windows a capture taken with `--window` lists
- The titles PipeWire holds of a stream
- With `--redact-app-ids`, and only then, the application identifiers of those windows

### How a value is found

Most kinds are learned first and replaced afterwards. A value is learned from the capture's header,
from the fields in which logind, PipeWire and the kernel input dissector put such values, and from
shapes anywhere in the text. A learned value is then replaced wherever it stands as a whole word.
Where it stands inside a longer word it is left, and the command counts those places: When there are
any, the last line it prints begins with `LOOK THESE OVER`. A name shorter than three characters is
replaced only in a field known to hold one.

The text that is searched is every text of a record: Its member, the kind of its resource, and each
key, each text value and each byte value that is text of its payload. To it come the header's host
and machine, the runtime directory and the display's name, each dissector's detail, and in a set the
file names. The name of
a field the redaction itself goes by (`user`, `uid`, `title`) is never replaced.

The rules, kind by kind:

- **Login and host names** are matched without regard to the case of ASCII letters, and the
  spellings of one name share one placeholder.
- **The machine identifier** is matched in either case, with the dashes of a UUID's spelling or
  without.
- **Home directories** are `/home/<name>` and `/Users/<name>`, which also teach the login name.
  `/Users/Shared` is nobody's.
  Nothing in a capture's header says where the user's home is, and none is invented: A home
  directory anywhere else (`/srv/people/<name>`, `~<name>`) is found only by the login name in it,
  and only when something else in the capture, or in the set, taught that name. A capture that names
  its user nowhere but in such a path keeps the name.
- **The superuser** is never replaced: The login name `root` in any case, the user identifier 0,
  the group identifier 0 and the home directory `/root`, wherever they stand, and with them a
  directory named `root` under `/home` or `/Users`. They are the same on every machine and name
  nobody, and a reader has to be able to see that something belongs to the superuser: The health
  summary's finding INPUT-008 rests on who owns `/dev/uinput`. A capture taken as the superuser
  therefore says so in its bundle. The name inside a longer word (`wlroots`) is not counted as a
  value left behind.
- **Escaped slashes**: A text in which every `/` is written `\/`, as a program's JSON output held as
  text has it, is read with plain slashes and written back as it was spelled. In a text that mixes
  both, a home directory is also found with its slashes escaped once or twice.
- **User, group and session identifiers** are small numbers and short words, so they are replaced
  only where something says what they are: In the fields `uid`, `pipewire.sec.uid`,
  `effective_uid`, `gid`, `pipewire.sec.gid`, `effective_gid`, `groups`, `session_id` and
  `application.process.session-id`, and in the text after `/run/user/`, `/login1/user/_` and
  `/login1/session/`, in `user-<id>.slice`, `user@<id>.service`, `user-runtime-dir@<id>.service` and
  `session-<id>.scope`, and after `UID=`, `uid=`, `GID=` and `gid=`. The same number standing alone
  in a sentence is not found.
- **Bus unique names** are a colon, digits, a dot and digits, with no letter, digit, underscore or
  colon before and no digit, letter or further `.digits` after. A clock value (`10:31:05.512`) is none. An X
  display written `:0.0` has the same shape and is replaced.
- **The output identifier** is the `uuid` field of the `kde-output-device` records, replaced there
  and wherever else the same value stands. A `uuid` in another mechanism's record is not known to be
  one.
- **Window titles** are learned from the toplevel records of `ext-image-copy` and replaced wherever
  one stands whole or as a word. **Stream titles** are the fields `media.name`, `media.title` and
  `window.title`, and are replaced in those fields only, since such a title is often a plain word
  (`Playback`). A title of several words that also stands elsewhere is counted as left.

The four kinds of address are not learned. Each is told by its shape wherever it stands, and where a
shape cannot tell an address from something else, the text is replaced:

- **A MAC address** is six groups of two hexadecimal digits with one separator throughout: A colon,
  a hyphen, or an underscore as in `bluez_output.AA_BB_CC_DD_EE_FF.1`. One address in several
  spellings has one placeholder. Not taken: A longer run of such groups (a dump of bytes), one with a
  letter or digit right against it, one written with hyphens or underscores that holds no letter (as
  likely a date and a time), and the all-zero and broadcast addresses.
- **An IPv4 address** is four decimal numbers of 0 to 255, none with a leading zero, with dots
  between them. Not taken: One with a letter, a digit, a dot or an underscore right before it, or a
  letter, a digit or `.digit` right after it (a longer number, as in `libexample.so.1.4.2.1`); one
  that reads as a version, which is one in a field whose name holds `version`, one after a word that
  ends in `version` or is `ver`, `v`, `release`, `rev` or `revision`, one joined to a name by a
  hyphen or an underscore (`example-1.4.2.1`), and one with a `+` or `~` suffix (`1.4.2.1+b1`); and
  `0.0.0.0`, `127.x.x.x` and every one that begins with 255. A version of four numbers after a bare
  name and a space (`Example 1.4.2.1`) is taken for an address and replaced.
- **An IPv6 address** is eight groups of one to four hexadecimal digits with colons between them, or
  fewer with one `::`. It has to hold a decimal digit, and no letter, digit, colon or dot may stand
  right against it. A clock value, a PCI address (`0000:00:1f.3`) and a name such as `std::fd` are
  none. Not taken: `::`, `::1` and the all-zero address. An address is replaced in the spelling it
  stands in, so two spellings of one address are two placeholders. Eight groups of two digits with
  colons are taken, whatever they were meant as.
- **A mail address** is a local part of letters, digits and `. _ % + -`, an `@`, and a domain of at
  least two labels whose last is two or more letters. The name of a systemd unit
  (`user@1000.service`) is none. Whose address it is makes no difference: The addresses of
  PipeWire's authors in its modules' `module.author` property are replaced like any other, because
  nothing in the text tells an author's address from the user's. The name beside the address stays.
  A file name such as `icon@2x.png` has the shape and is replaced.

### What is kept

Listed as kept in a bundle and in a set's manifest:

- The boot identifier. Two captures are held to one clock by their machine and boot identifiers, so
  it is kept as recorded. It is a random number of one boot, and the journal of that boot holds the
  same value.
- Process identifiers
- Program and library paths outside a home directory, and a home directory that is not under
  `/home` or `/Users`
- The superuser, wherever it stands: The login name `root`, the user identifier 0, the group
  identifier 0 and the home directory `/root`
- The names of the compositor, of applications and of outputs
- What an output interface sent about a monitor: Its make, model, serial number and EDID
- Input devices as the kernel lists them: Name, bus, vendor and product numbers, and the paths the
  kernel gives them. An address in one of them is replaced as an address.
- A name or a serial number that a device, a program or a person put into a name of its own: The
  redaction knows no person's name.
- The wall-clock time the capture was closed and each record's time since the machine started.
  Together they give the time the machine was started.
- The cookie of the PipeWire core, a random number of one run of the daemon
- The locale a program runs in (`application.language`)
- A stream's title where it stands outside the three fields named above
- Addresses that name no machine, and four numbers with dots that read as a version
- Byte values that are not text. A byte value is text when it is valid UTF-8 with no control
  character but a tab and the ends of lines. Such a value is redacted as the text it is, and is
  then as long as that text. Any other byte value is a structure, which replacing a part of would
  break, and is kept byte for byte: A private value inside one stays.
- A value spelled another way than it was learned in: Percent-encoded, in hexadecimal or in base64
- A window's identifier, which its compositor made up, and the titles and application identifiers
  of the toolkit's own two windows
- The application identifiers of other windows, unless `--redact-app-ids` is given

Anything that is not one of the kinds replaced is kept as well. The redaction knows the kinds of
value above and nothing else: A private detail of another kind, in a property some program set or
in a message some service sent, stays where it is. A capture taken with `--keep-content` holds the
first bytes of a clipboard selection. Where they are text they are searched like any text, and what
they say beyond the kinds above stays.

`dsitell scrub` reads the `.json` and `.jsonl` files of a directory and tells one document from a
long run's stream by the content. A file with another extension is not read, and is listed as not
taken.

A placeholder is the kind and a tag, as `<user-3fa9c2d1>`. The tag is the start of a keyed SHA-256
of the value, so one real value is one placeholder throughout a file or a set. The key is made from
the machine identifier, which the redacted copy no longer holds, so a guess at a login name cannot
be checked against a tag. The machine identifier's own tag is keyed with nothing, so that one
machine reads the same in every bundle. Someone who already has a machine's identifier can
therefore tell that a bundle came from that machine, and can do more: The key of every other tag
is made from the machine identifiers the bundle or the set names and from nothing else, so someone
who has them all can test a guess at a login name, a host name or a title against each tag.

The redaction is a best effort. Its tests run on invented captures, the fixtures of this repository,
and it has had no review from outside the project.

**Read a bundle before you post it.** It is a JSON file. Search it for your login name, your host
name and anything else you would not want public. If you find one, do not post the file, and tell us
as described at the top.
