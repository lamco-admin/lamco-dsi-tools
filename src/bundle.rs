//! The redacted bundle: a copy of a capture fit to attach to a bug report.
//!
//! Fifteen kinds of value are replaced with placeholders. Eight are learned
//! from the capture: Login names, user and group identifiers, host names,
//! the machine identifier, home directory paths, login session identifiers
//! and bus unique names. One is an output's identifier as `KWin` made it
//! up. Four are told by their shape wherever they stand, and are the
//! business of [`crate::address_shape`]: MAC, IPv4, IPv6 and mail
//! addresses. Two are what other programs were showing or playing: The
//! titles of the windows a capture taken with `--window` lists, and the
//! titles `PipeWire` holds of a stream. A sixteenth, the application
//! identifiers of those windows, is replaced only when asked for: An
//! application's identifier names the program and no person, and a report
//! is usually about which program it was. The same real value always
//! becomes the same placeholder, so a reader can still see that two records
//! concern the same user or the same bus connection.
//!
//! A placeholder is the kind and a tag: `<user-3fa9c2d1>`. The tag is the
//! start of a keyed SHA-256 of the value, so it belongs to the value and not
//! to the order values were met in. Numbering each file afresh made two
//! different machines both `<machine-id-1>`, and a tool that read two bundles
//! would have taken them for one machine. Now equal values have equal
//! placeholders and different values different ones, in one file, across a
//! set, and for a machine identifier across any two files at all
//! ([`placeholder_key`] says what each kind is keyed with, and why the tag
//! cannot be worked back to the value).
//!
//! The work is two passes over the capture. The first learns the values, from
//! the fields that are known to hold them and from the shapes of paths, unit
//! names and bus names in any text. The second replaces them wherever they
//! occur, and the addresses with them. Both read every text of a record:
//! Its member, the kind of its resource, each key and each value of its
//! payload, and each byte value that is text. A name is only replaced where
//! it stands as a whole word, so a short login name is not cut out of the
//! middle of an unrelated one; what that leaves behind is counted and
//! reported.
//!
//! What a value is matched by, kind by kind:
//!
//! - A login name and a host name are matched without regard to the case of
//!   ASCII letters, and the spellings of one name share one placeholder.
//! - The machine identifier is matched in either case, and with the dashes
//!   of a UUID's spelling or without.
//! - A home directory is `/home/<name>` or `/Users/<name>`, which also teach
//!   the login name. No other directory is known to be one: Nothing in a
//!   capture's header says where the user's home is, so a home elsewhere is
//!   found only by the login name in it, once something else taught that
//!   name.
//! - The superuser is never replaced ([`SUPERUSER`]): The login name `root`,
//!   the user identifier 0, the group identifier 0 and the home directory
//!   `/root` stay as they are wherever they stand. They are the same on
//!   every machine and name nobody, and a reader has to be able to see that
//!   something is the superuser's, as the health summary does when it reads
//!   who owns `/dev/uinput`.
//! - A text in which every `/` is written `\/`, as a program's JSON output
//!   held as text has it, is read with plain slashes and written back as it
//!   was spelled.
//! - A user, group or session identifier is a small number or a short word,
//!   so it is replaced only in a field known to hold one and inside one of
//!   the frames text names one in ([`USER_ID_FRAMES`], [`GROUP_ID_FRAMES`],
//!   [`SESSION_FRAMES`]).
//! - A stream's title is replaced in the three fields that hold one and
//!   nowhere else: It is often a plain word (`Playback`), and replacing that
//!   word everywhere would take the sense out of the rest.

use serde::Serialize;

use crate::address_shape::{self, Shape};
use crate::capture::Capture;
use crate::fingerprint::Sha256;
use crate::record::Native;

/// A kind of value the bundle replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    LoginName,
    UserId,
    GroupId,
    HostName,
    MachineId,
    HomeDirectory,
    SessionId,
    BusName,
    OutputId,
    MacAddress,
    Ipv4Address,
    Ipv6Address,
    MailAddress,
    WindowTitle,
    MediaTitle,
    AppId,
}

/// The mechanism whose `uuid` field is an output's identifier: `KWin` makes
/// one up for each output and keeps it, for all a capture shows, for as
/// long as it knows the output.
const OUTPUT_DEVICE_MECHANISM: &str = "kde-output-device";

impl Kind {
    const ALL: [Self; 16] = [
        Self::LoginName,
        Self::UserId,
        Self::GroupId,
        Self::HostName,
        Self::MachineId,
        Self::HomeDirectory,
        Self::SessionId,
        Self::BusName,
        Self::OutputId,
        Self::MacAddress,
        Self::Ipv4Address,
        Self::Ipv6Address,
        Self::MailAddress,
        Self::WindowTitle,
        Self::MediaTitle,
        Self::AppId,
    ];

    /// The word inside the placeholder, before its tag: `user`, `host`.
    fn stem(self) -> &'static str {
        match self {
            Self::LoginName => "user",
            Self::UserId => "uid",
            Self::GroupId => "gid",
            Self::HostName => "host",
            Self::MachineId => "machine-id",
            Self::HomeDirectory => "home",
            Self::SessionId => "session",
            Self::BusName => "bus",
            Self::OutputId => "output-id",
            Self::MacAddress => "mac",
            Self::Ipv4Address => "ipv4",
            Self::Ipv6Address => "ipv6",
            Self::MailAddress => "mail",
            Self::WindowTitle => "title",
            Self::MediaTitle => "media-title",
            Self::AppId => "app-id",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::LoginName => "login names",
            Self::UserId => "user identifiers",
            Self::GroupId => "group identifiers",
            Self::HostName => "host names",
            Self::MachineId => "machine identifiers",
            Self::HomeDirectory => "home directory paths",
            Self::SessionId => "login session identifiers",
            Self::BusName => "bus unique names",
            Self::OutputId => "output identifiers",
            Self::MacAddress => "MAC addresses",
            Self::Ipv4Address => "IPv4 addresses",
            Self::Ipv6Address => "IPv6 addresses",
            Self::MailAddress => "mail addresses",
            Self::WindowTitle => "window titles",
            Self::MediaTitle => "stream titles",
            Self::AppId => "application identifiers of windows",
        }
    }

    /// The kind a window's own field holds: What a toplevel's handle sent
    /// of it. Nothing for the identifier, which the compositor made up.
    fn of_window_field(key: &str) -> Option<Self> {
        match key {
            "title" => Some(Self::WindowTitle),
            "app_id" => Some(Self::AppId),
            _ => None,
        }
    }

    /// The kind a field holds, by the field's own name: logind's, the
    /// property names `PipeWire` gives its core, its clients and its
    /// streams, and what the kernel input dissector says of the node and of
    /// who it runs as. `uuid` is an output's identifier in the records of
    /// one mechanism only, since the word is used for much else.
    fn of_field(key: &str, mechanism: &str) -> Option<Self> {
        match key {
            "user" | "user-name" | "application.process.user" => Some(Self::LoginName),
            "uid" | "pipewire.sec.uid" | "effective_uid" => Some(Self::UserId),
            "gid" | "pipewire.sec.gid" | "effective_gid" | "groups" => Some(Self::GroupId),
            "host-name" | "application.process.host" => Some(Self::HostName),
            "application.process.machine-id" => Some(Self::MachineId),
            "session_id" | "application.process.session-id" => Some(Self::SessionId),
            "media.name" | "media.title" | "window.title" => Some(Self::MediaTitle),
            "uuid" if mechanism == OUTPUT_DEVICE_MECHANISM => Some(Self::OutputId),
            _ => None,
        }
    }

    fn of_shape(shape: Shape) -> Self {
        match shape {
            Shape::Mac => Self::MacAddress,
            Shape::Ipv4 => Self::Ipv4Address,
            Shape::Ipv6 => Self::Ipv6Address,
            Shape::Mail => Self::MailAddress,
        }
    }

    /// Whether the case of ASCII letters is set aside when a value of this
    /// kind is looked for. A host name has no case, a login name is told
    /// from another by more than its case on no machine worth the name, and
    /// the two identifiers and the addresses are hexadecimal or have none.
    fn without_regard_to_case(self) -> bool {
        matches!(
            self,
            Self::LoginName
                | Self::HostName
                | Self::MachineId
                | Self::OutputId
                | Self::MacAddress
                | Self::Ipv6Address
                | Self::MailAddress
        )
    }

    /// The one spelling a value is learned in, so that every spelling of it
    /// has one placeholder.
    fn canonical(self, real: &str) -> String {
        match self {
            Self::MachineId => {
                let lower = real.to_ascii_lowercase();
                let plain = lower.replace('-', "");
                if dashed(&plain).as_deref() == Some(lower.as_str()) {
                    plain
                } else {
                    lower
                }
            }
            kind if kind.without_regard_to_case() => real.to_ascii_lowercase(),
            _ => real.to_owned(),
        }
    }

    /// Other spellings a value of this kind is written in, which get its
    /// placeholder: The machine identifier with the dashes of a UUID, and a
    /// home directory with its slashes escaped once or twice, for a text
    /// that has some of its slashes escaped and not all.
    fn other_spellings(self, canonical: &str) -> Vec<String> {
        match self {
            Self::MachineId => dashed(canonical).into_iter().collect(),
            Self::HomeDirectory => vec![
                canonical.replace('/', "\\/"),
                canonical.replace('/', "\\\\/"),
            ],
            _ => Vec::new(),
        }
    }
}

/// Thirty-two hexadecimal digits in the spelling of a UUID, 8-4-4-4-12.
fn dashed(identifier: &str) -> Option<String> {
    let shaped = identifier.len() == 32 && identifier.bytes().all(|b| b.is_ascii_hexdigit());
    shaped.then(|| {
        format!(
            "{}-{}-{}-{}-{}",
            &identifier[..8],
            &identifier[8..12],
            &identifier[12..16],
            &identifier[16..20],
            &identifier[20..]
        )
    })
}

/// What was replaced, for one kind.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct KindCount {
    pub kind: Kind,
    /// The form of the placeholder, with `ID` for its tag: Eight or more
    /// hexadecimal digits, which belong to the value replaced.
    pub placeholder: String,
    /// How many different real values were found.
    pub distinct: usize,
    /// How many places a value was replaced in.
    pub replacements: usize,
    /// Places where a learned value still occurs and was left as it is: As
    /// part of a longer word, or, for a stream's title of several words,
    /// outside the fields it is replaced in.
    pub left_inside_longer_words: usize,
}

/// What a bundle states about its own redaction.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RedactionReport {
    pub replaced: Vec<KindCount>,
    /// The sum of what every kind left where it is. Anything but zero is
    /// for a person to look over before the copy goes anywhere.
    pub left_inside_longer_words: usize,
    /// What is deliberately still in the bundle.
    pub kept: Vec<&'static str>,
}

/// What a redaction was asked for beyond what it always does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    /// Replace the application identifiers of the windows a capture lists
    /// (`--redact-app-ids`). Without it they are kept, and said to be.
    pub app_ids: bool,
}

/// The mechanism whose records list a session's windows, and the members
/// that hold what a toplevel's handle sent of it.
const WINDOW_MECHANISM: &str = "ext-image-copy";
const WINDOW_MEMBERS: [&str; 3] = ["toplevel.title", "toplevel.app_id", "create_source"];

/// The windows of the toolkit itself, by title and by application
/// identifier. They name no person and no other program, and a reader of a
/// bundle needs them to see which window a capture took, so they are never
/// replaced. A test in the window's module holds them to what it sets.
pub(crate) const TOOLKIT_WINDOWS: [(&str, &str); 2] = [
    ("dsisee input witness", "dsisee-input-witness"),
    ("dsido screen animate", "dsido-screen-animate"),
];

/// Said of the application identifiers when they were not replaced.
const KEPT_APP_IDS: &str = "the application identifiers of the windows a capture taken with \
                            --window lists, which name programs (--redact-app-ids replaces them)";

/// Said in every bundle, so a person knows what to look over before sending
/// it on.
const KEPT: &[&str] = &[
    "the boot identifier, so that bundles from one boot can be told from others",
    "process identifiers",
    "program and library paths outside a home directory, and a home directory that is not \
     under /home or /Users",
    "the superuser, wherever it stands: The login name root, the user identifier 0, the group \
     identifier 0 and the home directory /root. They name nobody, and a reader has to be able \
     to see that something belongs to the superuser, as the owner of /dev/uinput does",
    "the names of the compositor, of applications and of outputs",
    "what an output interface sent about a monitor: Its make, model, serial number and EDID",
    "input devices as the kernel lists them: Name, bus, vendor and product numbers, and the \
     paths the kernel gives them",
    "a name or a serial number that a device, a program or a person put into a name of its own",
    "the wall-clock time the capture was closed and each record's time since the machine \
     started, which together give the time it was started",
    "the cookie of the PipeWire core, a random number of one run of the daemon",
    "the locale a program runs in (application.language)",
    "a stream's title where it stands outside the fields media.name, media.title and \
     window.title (one of several words is counted there, one of a single word is not)",
    "addresses that name no machine: Loopback, unspecified and broadcast addresses and netmasks",
    "four numbers with dots that read as a version",
    "byte values that are not text",
    "a value spelled another way than it was learned in: Percent-encoded, in hexadecimal or \
     in base64",
    "a window's identifier, which its compositor made up, and the titles and application \
     identifiers of the toolkit's own two windows",
];

/// A name shorter than this is replaced only in a field known to hold one. As
/// a bare word it is too likely to be something else.
const SHORTEST_BARE_WORD: usize = 3;

struct Learned {
    kind: Kind,
    /// The value in its kind's one spelling ([`Kind::canonical`]), or
    /// another spelling of a value that has a placeholder already.
    real: String,
    placeholder: String,
}

struct Redactor {
    learned: Vec<Learned>,
    replacements: [usize; Kind::ALL.len()],
    /// What the tags of every kind but the machine identifier are keyed
    /// with ([`placeholder_key`]).
    key: String,
    asked: Asked,
    /// The mechanism of the record being read, which decides what some
    /// fields hold. Empty outside a record.
    mechanism: String,
    /// Whether the value being read is under a key that names a version.
    version_field: bool,
}

/// The fewest hexadecimal digits of a tag: 32 bits, which keeps a
/// placeholder short and makes two values of one capture share a tag about
/// once in four thousand million pairs. Two that do share one are told apart
/// by a longer tag.
const TAG_DIGITS: usize = 8;

/// What separates the parts of what a tag is the digest of. No part holds
/// it: A key is hexadecimal, a stem is a word, and the value comes last.
const TAG_SEPARATOR: &[u8] = &[0];

/// The key the placeholders of a capture, or of a set, are derived with.
///
/// It is a digest of the machine identifiers the captures name, sorted, so
/// a file bundled by itself and the same file scrubbed as a set of one get
/// the same placeholders, and so do two files of one machine bundled apart.
/// The machine identifier is what makes the tags safe to publish: It is 128
/// random bits that the redacted copy no longer holds, so a reader who
/// guesses a login name or a user identifier has nothing to check the guess
/// against. A plain digest of `1000` would be the same in every bundle
/// anybody published, and would give the value away.
///
/// Captures that name no machine are keyed by their own unredacted content,
/// which a reader does not have either. Their placeholders are then their
/// own: Nothing ties them to another file, which is right, since nothing in
/// such a capture says which machine it came from.
fn placeholder_key(captures: &[&Capture]) -> String {
    let mut machines: Vec<&str> = captures
        .iter()
        .filter_map(|capture| capture.clock.machine_id.as_deref())
        .collect();
    machines.sort_unstable();
    machines.dedup();
    let mut digest = Sha256::default();
    if machines.is_empty() {
        digest.update(b"content");
        for capture in captures {
            digest.update(TAG_SEPARATOR);
            digest.update(
                serde_json::to_string(capture)
                    .unwrap_or_default()
                    .as_bytes(),
            );
        }
    } else {
        digest.update(b"machines");
        for machine in machines {
            digest.update(TAG_SEPARATOR);
            digest.update(machine.as_bytes());
        }
    }
    digest.finish()
}

/// The whole tag of one value, as 64 hexadecimal digits.
///
/// A machine identifier is keyed with nothing but itself. It is random and
/// long, so its digest gives nothing away, and leaving the key out is what
/// makes one machine read the same in every bundle and every set, whatever
/// else was redacted beside it.
fn tag_of(kind: Kind, real: &str, key: &str) -> String {
    let mut digest = Sha256::default();
    if kind != Kind::MachineId {
        digest.update(key.as_bytes());
    }
    for part in [kind.stem().as_bytes(), real.as_bytes()] {
        digest.update(TAG_SEPARATOR);
        digest.update(part);
    }
    digest.finish()
}

fn slot(kind: Kind) -> usize {
    Kind::ALL.iter().position(|k| *k == kind).unwrap_or(0)
}

/// A hyphen and a dot end a word: `PipeWire` names a client's core
/// `pipewire-<login>-<pid>`, and a login name set off like that is still the
/// login name.
fn is_word_character(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The bus unique names inside a text, as where a fault's message names the
/// connection that did not answer.
///
/// A name is taken where nothing that makes it part of something longer
/// stands against it: No letter, digit or colon before it, which leaves a
/// clock value alone (`10:31:05.512`), and no digit, letter or further
/// `.digits` after it.
fn bus_names_in(text: &str) -> Vec<&str> {
    let digits = |from: usize| text[from..].bytes().take_while(u8::is_ascii_digit).count();
    text.match_indices(':')
        .filter_map(|(at, _)| {
            let joined = text[..at]
                .chars()
                .next_back()
                .is_some_and(|c| is_word_character(c) || c == ':');
            let left = digits(at + 1);
            let dot = at + 1 + left;
            let right = if text[dot..].starts_with('.') {
                digits(dot + 1)
            } else {
                0
            };
            let end = dot + 1 + right;
            if joined || left == 0 || right == 0 {
                return None;
            }
            let mut after = text[end..].chars();
            let goes_on = match after.next() {
                Some('.') => after.next().is_some_and(|c| c.is_ascii_digit()),
                next => next.is_some_and(is_word_character),
            };
            (!goes_on).then(|| &text[at..end])
        })
        .collect()
}

/// What stands around an identifier where a text names one: Before it, and
/// after it. An empty second part is an identifier that ends where its
/// characters do.
type Frame = (&'static str, &'static str);

/// Where a text names a user identifier: logind's runtime directory and its
/// object path, the three systemd units made for a user, and the `UID=` or
/// `uid=` of an environment, a journal field or the `id` program.
const USER_ID_FRAMES: [Frame; 7] = [
    ("/run/user/", ""),
    ("/login1/user/_", ""),
    ("user-", ".slice"),
    ("user@", ".service"),
    ("user-runtime-dir@", ".service"),
    ("UID=", ""),
    ("uid=", ""),
];
/// Where a text names a group identifier.
const GROUP_ID_FRAMES: [Frame; 2] = [("GID=", ""), ("gid=", "")];
/// Where a text names a session identifier: logind's object path, which
/// spells it its own way, and the scope systemd runs the session in.
const SESSION_PATH: Frame = ("/login1/session/", "");
const SESSION_SCOPE: Frame = ("session-", ".scope");
const SESSION_FRAMES: [Frame; 2] = [SESSION_PATH, SESSION_SCOPE];

/// The directories a user's home is the child of, on Linux and on macOS.
const HOME_PARENTS: [&str; 2] = ["/home/", "/Users/"];
/// A child of `/Users` that is nobody's home.
const NOBODYS_HOME: &str = "Shared";
/// The superuser, as each kind that could hold it spells it. None of these
/// is learned, so none is replaced and none is counted as left behind: They
/// are the same on every machine and name nobody, and what a capture says
/// belongs to the superuser has to stay readable as that. The home needs no
/// rule beyond not being learned, since no shape here finds `/root`.
const SUPERUSER: [(Kind, &str); 4] = [
    (Kind::LoginName, "root"),
    (Kind::UserId, "0"),
    (Kind::GroupId, "0"),
    (Kind::HomeDirectory, "/root"),
];

/// Whether a value of a kind is the superuser's. A login name is compared
/// as it is learned, without regard to case.
fn names_the_superuser(kind: Kind, real: &str) -> bool {
    let canonical = kind.canonical(real);
    SUPERUSER
        .iter()
        .any(|(of, value)| *of == kind && *value == canonical)
}

/// What is inside each frame of its kind in a text, up to the first
/// character that `ends` it.
fn framed(text: &str, frame: Frame, ends: fn(char) -> bool) -> Vec<&str> {
    let (before, after) = frame;
    text.match_indices(before)
        .filter_map(|(at, _)| {
            let rest = &text[at + before.len()..];
            let found = &rest[..rest.find(ends).unwrap_or(rest.len())];
            (!found.is_empty() && rest[found.len()..].starts_with(after)).then_some(found)
        })
        .collect()
}

/// A path's first segment ends at the next slash, and at whatever a path is
/// set off with where it stands in a sentence, a list or another program's
/// output.
fn ends_path_segment(c: char) -> bool {
    c.is_whitespace() || "/:\"'\\,;()[]{}<>|&=*?`".contains(c)
}

fn is_not_digit(c: char) -> bool {
    !c.is_ascii_digit()
}

fn is_not_word_character(c: char) -> bool {
    !is_word_character(c)
}

/// What may stand around a value for it to be replaced, and whether the
/// case of ASCII letters counts.
#[derive(Clone, Copy)]
struct Bounds {
    before: fn(Option<char>) -> bool,
    after: fn(Option<char>) -> bool,
    any_case: bool,
}

impl Bounds {
    /// A whole word.
    const WORD: Self = Self {
        before: not_in_a_word,
        after: not_in_a_word,
        any_case: false,
    };
    /// Wherever it stands.
    const ANYWHERE: Self = Self {
        before: anything,
        after: anything,
        any_case: false,
    };

    fn in_any_case(self) -> Self {
        Self {
            any_case: true,
            ..self
        }
    }

    fn ending(self, after: fn(Option<char>) -> bool) -> Self {
        Self { after, ..self }
    }
}

/// Where the placeholders of a text stand, each with the frame it stands
/// in. A value is never replaced inside one: A login name may be the very
/// word a placeholder begins with, or the `user` of `/run/user/`.
fn placeholder_spans(text: &str) -> Vec<(usize, usize)> {
    let frames = USER_ID_FRAMES
        .iter()
        .chain(&GROUP_ID_FRAMES)
        .chain(&SESSION_FRAMES);
    text.match_indices('<')
        .filter_map(|(start, _)| {
            let rest = &text[start + 1..];
            let length = rest.find('>')?;
            let (stem, tag) = rest[..length].rsplit_once('-')?;
            let shaped = Kind::ALL.iter().any(|kind| kind.stem() == stem)
                && tag.len() >= TAG_DIGITS
                && tag.bytes().all(|b| b.is_ascii_hexdigit());
            let framed_by = frames
                .clone()
                .filter(|(before, _)| text[..start].ends_with(before))
                .map(|(before, _)| before.len())
                .max()
                .unwrap_or(0);
            shaped.then_some((start - framed_by, start + length + 2))
        })
        .collect()
}

/// Where `needle` stands in `text`, outside every placeholder. Lowering the
/// case of ASCII letters moves no byte, so a place found in the lowered
/// text is the same place in the text.
fn occurrences(text: &str, needle: &str, any_case: bool) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let places: Vec<usize> = if any_case {
        text.to_ascii_lowercase()
            .match_indices(&needle.to_ascii_lowercase())
            .map(|(at, _)| at)
            .collect()
    } else {
        text.match_indices(needle).map(|(at, _)| at).collect()
    };
    if places.is_empty() {
        return places;
    }
    let held = placeholder_spans(text);
    places
        .into_iter()
        .filter(|at| {
            held.iter()
                .all(|(start, end)| at + needle.len() <= *start || end <= at)
        })
        .collect()
}

/// Replace `needle` where the characters around it allow, and count.
fn replace_bounded(text: &str, needle: &str, replacement: &str, bounds: Bounds) -> (String, usize) {
    let places = occurrences(text, needle, bounds.any_case);
    if places.is_empty() {
        return (text.to_owned(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut count = 0;
    let mut copied_to = 0;
    for at in places {
        if at < copied_to {
            continue;
        }
        let end = at + needle.len();
        if !(bounds.before)(text[..at].chars().next_back())
            || !(bounds.after)(text[end..].chars().next())
        {
            continue;
        }
        out.push_str(&text[copied_to..at]);
        out.push_str(replacement);
        copied_to = end;
        count += 1;
    }
    out.push_str(&text[copied_to..]);
    (out, count)
}

/// Replace an identifier inside each frame it is named in.
fn replace_framed(
    text: &str,
    real: &str,
    placeholder: &str,
    frames: &[Frame],
    ends: fn(Option<char>) -> bool,
) -> (String, usize) {
    let mut out = text.to_owned();
    let mut total = 0;
    for (before, after) in frames {
        // A frame with a second part ends the identifier itself.
        let after_ok = if after.is_empty() { ends } else { anything };
        let (next, count) = replace_bounded(
            &out,
            &format!("{before}{real}{after}"),
            &format!("{before}{placeholder}{after}"),
            Bounds::ANYWHERE.ending(after_ok),
        );
        out = next;
        total += count;
    }
    (out, total)
}

fn anything(_: Option<char>) -> bool {
    true
}

fn not_in_a_word(neighbor: Option<char>) -> bool {
    !neighbor.is_some_and(is_word_character)
}

fn not_a_digit(neighbor: Option<char>) -> bool {
    !neighbor.is_some_and(|c| c.is_ascii_digit())
}

fn ends_a_path_segment(neighbor: Option<char>) -> bool {
    neighbor.is_none_or(ends_path_segment)
}

/// Whether every slash of a text is written `\/`, as JSON allows and some
/// programs print.
fn every_slash_is_escaped(text: &str) -> bool {
    let escaped = text.matches("\\/").count();
    escaped > 0 && escaped == text.matches('/').count()
}

/// A text with `\/` read as `/`, however often it was escaped.
fn with_plain_slashes(text: &str) -> std::borrow::Cow<'_, str> {
    let mut plain = std::borrow::Cow::Borrowed(text);
    while plain.contains("\\/") {
        plain = std::borrow::Cow::Owned(plain.replace("\\/", "/"));
    }
    plain
}

/// A byte value as the text it is: Valid UTF-8 with no control character
/// but a tab and the ends of lines. A text is what a clipboard's kept
/// content or a program's output is; bytes with anything else in them are a
/// structure, which replacing a part of would break.
fn text_of_bytes(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok().filter(|text| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
    })
}

/// Whether a key is the name of a field the redaction knows.
fn is_known_field(key: &str, mechanism: &str) -> bool {
    Kind::of_field(key, mechanism).is_some() || Kind::of_window_field(key).is_some()
}

fn names_a_version(key: &str) -> bool {
    key.to_ascii_lowercase().contains("version")
}

impl Redactor {
    fn keyed_for(captures: &[&Capture], asked: Asked) -> Self {
        Self {
            learned: Vec::new(),
            replacements: [0; Kind::ALL.len()],
            key: placeholder_key(captures),
            asked,
            mechanism: String::new(),
            version_field: false,
        }
    }

    /// Whether a kind is replaced in this redaction.
    fn replaces(&self, kind: Kind) -> bool {
        kind != Kind::AppId || self.asked.app_ids
    }

    /// What a record that lists a window says of it: Its title, and its
    /// application identifier when those are replaced. The toolkit's own
    /// windows are left as they are.
    fn learn_from_window(&mut self, payload: &Native) {
        let Native::Map(fields) = payload else {
            return;
        };
        for (key, value) in fields {
            let (Some(kind), Some(real)) = (Kind::of_window_field(key), value.as_str()) else {
                continue;
            };
            let own = TOOLKIT_WINDOWS
                .iter()
                .any(|(title, app_id)| real == *title || real == *app_id);
            if self.replaces(kind) && !real.is_empty() && !own {
                self.learn(kind, real);
            }
        }
    }

    /// The placeholder of a text that is, whole, a window's title or
    /// application identifier.
    fn whole_window_value(&mut self, text: &str) -> Option<String> {
        let known = self
            .learned
            .iter()
            .find(|l| matches!(l.kind, Kind::WindowTitle | Kind::AppId) && l.real == text)?;
        let (kind, placeholder) = (known.kind, known.placeholder.clone());
        self.replacements[slot(kind)] += 1;
        Some(placeholder)
    }

    /// The placeholder a value already has, in whichever spelling it is
    /// asked for.
    fn known(&self, kind: Kind, real: &str) -> Option<&str> {
        let canonical = kind.canonical(real);
        self.learned
            .iter()
            .find(|l| l.kind == kind && l.real == canonical)
            .map(|l| l.placeholder.as_str())
    }

    /// The placeholder for a real value, made on first sight.
    fn learn(&mut self, kind: Kind, real: &str) -> String {
        if let Some(known) = self.known(kind, real) {
            return known.to_owned();
        }
        let canonical = kind.canonical(real);
        let tag = tag_of(kind, &canonical, &self.key);
        // Two values whose tags begin alike are told apart by more of the
        // tag, never by which was met first.
        let taken = |candidate: &str| self.learned.iter().any(|l| l.placeholder == candidate);
        let placeholder = (TAG_DIGITS..=tag.len())
            .step_by(2)
            .map(|digits| format!("<{}-{}>", kind.stem(), &tag[..digits]))
            .find(|candidate| !taken(candidate))
            .unwrap_or_else(|| format!("<{}-{tag}>", kind.stem()));
        for spelling in kind.other_spellings(&canonical) {
            self.learn_alias(kind, &spelling, &placeholder);
        }
        self.learned.push(Learned {
            kind,
            real: canonical,
            placeholder: placeholder.clone(),
        });
        placeholder
    }

    /// Another spelling of a value that already has a placeholder.
    fn learn_alias(&mut self, kind: Kind, real: &str, placeholder: &str) {
        if !self
            .learned
            .iter()
            .any(|l| l.kind == kind && l.real == real)
        {
            self.learned.push(Learned {
                kind,
                real: real.to_owned(),
                placeholder: placeholder.to_owned(),
            });
        }
    }

    /// What the shapes in a text teach. The addresses are not learned here:
    /// They are told by their shape again where they are replaced.
    fn learn_from_text(&mut self, text: &str) {
        for name in bus_names_in(text) {
            self.learn(Kind::BusName, name);
        }
        let plain = with_plain_slashes(text);
        for parent in HOME_PARENTS {
            for name in framed(&plain, (parent, ""), ends_path_segment) {
                // A directory of the superuser's name under one of these
                // is the superuser's, on a machine that keeps it there.
                if name != NOBODYS_HOME && !names_the_superuser(Kind::LoginName, name) {
                    self.learn(Kind::HomeDirectory, &format!("{parent}{name}"));
                    self.learn(Kind::LoginName, name);
                }
            }
        }
        for (kind, frames) in [
            (Kind::UserId, &USER_ID_FRAMES[..]),
            (Kind::GroupId, &GROUP_ID_FRAMES[..]),
        ] {
            for frame in frames {
                for id in framed(&plain, *frame, is_not_digit) {
                    self.learn_unless_superuser(kind, id);
                }
            }
        }
        for id in framed(&plain, SESSION_SCOPE, is_not_word_character) {
            self.learn(Kind::SessionId, id);
        }
    }

    /// A field known to hold a value teaches it, and a list in such a field
    /// each of its members.
    fn learn_from_field(&mut self, key: &str, value: &Native) {
        let Some(kind) = Kind::of_field(key, &self.mechanism) else {
            return;
        };
        let items = match value {
            Native::List(items) => items.as_slice(),
            one => std::slice::from_ref(one),
        };
        for real in items.iter().filter_map(scalar_text) {
            if !real.is_empty() {
                self.learn_unless_superuser(kind, &real);
            }
        }
    }

    /// Learn a value a field or a frame holds, unless it is the superuser's
    /// ([`SUPERUSER`]), which then has no placeholder and stays as it is.
    fn learn_unless_superuser(&mut self, kind: Kind, real: &str) {
        if !names_the_superuser(kind, real) {
            self.learn(kind, real);
        }
    }

    fn learn_from_native(&mut self, value: &Native) {
        match value {
            Native::Str(text) => self.learn_from_text(text),
            Native::Bytes(bytes) => {
                if let Some(text) = text_of_bytes(bytes) {
                    self.learn_from_text(text);
                }
            }
            Native::List(items) => items.iter().for_each(|item| self.learn_from_native(item)),
            Native::Map(fields) | Native::OpaqueRes { meta: fields, .. } => {
                for (key, value) in fields {
                    self.learn_from_text(key);
                    self.learn_from_field(key, value);
                    self.learn_from_native(value);
                }
                self.learn_session_path(value);
            }
            _ => {}
        }
    }

    /// logind spells a session's identifier a second way in its object path
    /// (`_32` for `2`). Both spellings get the one placeholder.
    fn learn_session_path(&mut self, map: &Native) {
        let (Some(id), Some(path)) = (
            map.get("session_id").and_then(scalar_text),
            map.get("object_path").and_then(Native::as_str),
        ) else {
            return;
        };
        let placeholder = self.learn(Kind::SessionId, &id);
        if let Some(spelled) = framed(path, SESSION_PATH, ends_path_segment).first() {
            self.learn_alias(Kind::SessionId, spelled, &placeholder);
        }
    }

    fn learn_from_capture(&mut self, capture: &Capture) {
        if let Some(host) = capture.host.as_deref().filter(|h| !h.is_empty()) {
            self.learn(Kind::HostName, host);
        }
        if let Some(machine_id) = &capture.clock.machine_id {
            self.learn(Kind::MachineId, machine_id);
        }
        if let Some(env) = &capture.environment {
            for text in [&env.xdg_runtime_dir, &env.wayland_display]
                .into_iter()
                .flatten()
            {
                self.learn_from_text(text);
            }
        }
        for detail in capture
            .dissectors
            .iter()
            .filter_map(|d| d.detail.as_deref())
        {
            self.learn_from_text(detail);
        }
        for record in &capture.records {
            self.mechanism = record.mechanism_id.to_string();
            self.learn_from_text(&record.member);
            if let Some(resource) = &record.resource {
                self.learn_from_text(&resource.kind);
            }
            self.learn_from_native(&record.payload);
            if record.mechanism_id == WINDOW_MECHANISM
                && WINDOW_MEMBERS.contains(&record.member.as_str())
            {
                self.learn_from_window(&record.payload);
            }
        }
        self.mechanism.clear();
    }

    /// Replace every address a text holds, each told by its shape.
    fn replace_addresses(&mut self, text: &str) -> String {
        let found = address_shape::find_in(text, self.version_field);
        if found.is_empty() {
            return text.to_owned();
        }
        let mut out = String::with_capacity(text.len());
        let mut copied_to = 0;
        for one in found {
            let kind = Kind::of_shape(one.shape);
            let placeholder = self.learn(kind, &one.canonical);
            out.push_str(&text[copied_to..one.start]);
            out.push_str(&placeholder);
            copied_to = one.end;
            self.replacements[slot(kind)] += 1;
        }
        out.push_str(&text[copied_to..]);
        out
    }

    /// Replace every private value in one text.
    fn redact_text(&mut self, text: &str) -> String {
        if every_slash_is_escaped(text) {
            let plain = text.replace("\\/", "/");
            return self.redact_plain(&plain).replace('/', "\\/");
        }
        self.redact_plain(text)
    }

    /// The addresses go first, so that a mail address is replaced whole
    /// before the login name inside it. Of the names the longer go first,
    /// so a home directory is replaced whole before its login name.
    fn redact_plain(&mut self, text: &str) -> String {
        let mut out = self.replace_addresses(text);
        let framed = |kind: Kind| matches!(kind, Kind::UserId | Kind::GroupId | Kind::SessionId);
        let mut order: Vec<usize> = (0..self.learned.len()).collect();
        // An identifier goes before every name, while the frame that tells
        // it is still as it was written: A login may be the word `user`.
        order.sort_by_key(|i| {
            let learned = &self.learned[*i];
            (!framed(learned.kind), std::cmp::Reverse(learned.real.len()))
        });

        for index in order {
            let Learned {
                kind,
                real,
                placeholder,
            } = &self.learned[index];
            let long_enough = real.len() >= SHORTEST_BARE_WORD;
            let (replaced, count) = match kind {
                Kind::HomeDirectory => replace_bounded(
                    &out,
                    real,
                    placeholder,
                    Bounds::ANYWHERE.ending(ends_a_path_segment),
                ),
                Kind::MachineId | Kind::OutputId => {
                    replace_bounded(&out, real, placeholder, Bounds::ANYWHERE.in_any_case())
                }
                Kind::LoginName | Kind::HostName if long_enough => {
                    replace_bounded(&out, real, placeholder, Bounds::WORD.in_any_case())
                }
                Kind::BusName => {
                    replace_bounded(&out, real, placeholder, Bounds::WORD.ending(not_a_digit))
                }
                // A title or an identifier inside a longer text, as where a
                // fault's message names the window that was asked for.
                Kind::WindowTitle | Kind::AppId if long_enough => {
                    replace_bounded(&out, real, placeholder, Bounds::WORD)
                }
                Kind::UserId => {
                    replace_framed(&out, real, placeholder, &USER_ID_FRAMES, not_a_digit)
                }
                Kind::GroupId => {
                    replace_framed(&out, real, placeholder, &GROUP_ID_FRAMES, not_a_digit)
                }
                Kind::SessionId => replace_framed(
                    &out,
                    real,
                    placeholder,
                    &SESSION_FRAMES,
                    ends_a_path_segment,
                ),
                // Too short to be told from another word; replaced where its
                // shape was found; or replaced in its own fields only.
                Kind::LoginName
                | Kind::HostName
                | Kind::WindowTitle
                | Kind::AppId
                | Kind::MacAddress
                | Kind::Ipv4Address
                | Kind::Ipv6Address
                | Kind::MailAddress
                | Kind::MediaTitle => continue,
            };
            self.replacements[slot(*kind)] += count;
            out = replaced;
        }
        out
    }

    /// The placeholder of a value in a field known to hold one, whatever
    /// its length or type. A number becomes the placeholder's text.
    fn placeholder_in_field(&mut self, kind: Kind, value: &Native) -> Option<Native> {
        let real = scalar_text(value)?;
        let placeholder = self.known(kind, &real)?.to_owned();
        self.replacements[slot(kind)] += 1;
        Some(Native::Str(placeholder))
    }

    /// A field known to hold a private value has the whole value replaced,
    /// and a list in such a field each of its members.
    fn redact_field(&mut self, key: &str, value: &Native) -> Option<Native> {
        let kind = Kind::of_field(key, &self.mechanism)?;
        let Native::List(items) = value else {
            return self.placeholder_in_field(kind, value);
        };
        let mut redacted = Vec::with_capacity(items.len());
        for item in items {
            let one = match self.placeholder_in_field(kind, item) {
                Some(placeholder) => placeholder,
                None => self.redact_native(item),
            };
            redacted.push(one);
        }
        Some(Native::List(redacted))
    }

    fn redact_native(&mut self, value: &Native) -> Native {
        match value {
            Native::Str(text) => Native::Str(
                self.whole_window_value(text)
                    .unwrap_or_else(|| self.redact_text(text)),
            ),
            // Bytes that are text are redacted as the text they are, and
            // are then as long as that text. Other bytes are kept.
            Native::Bytes(bytes) => match text_of_bytes(bytes) {
                Some(text) => Native::Bytes(self.redact_text(text).into_bytes()),
                None => value.clone(),
            },
            Native::List(items) => {
                Native::List(items.iter().map(|item| self.redact_native(item)).collect())
            }
            Native::Map(fields) => Native::Map(self.redact_fields(fields)),
            Native::OpaqueRes { kind, meta } => Native::OpaqueRes {
                kind: *kind,
                meta: self.redact_fields(meta),
            },
            other => other.clone(),
        }
    }

    fn redact_fields(&mut self, fields: &[(String, Native)]) -> Vec<(String, Native)> {
        fields
            .iter()
            .map(|(key, value)| {
                let outside = self.version_field;
                self.version_field = outside || names_a_version(key);
                let redacted = match self.redact_field(key, value) {
                    Some(redacted) => redacted,
                    None => self.redact_native(value),
                };
                self.version_field = outside;
                // The name of a field the redaction knows is the toolkit's
                // or a protocol's own word, and is what a reader finds the
                // field by: It stays, though a login may be spelled `user`.
                let key = if is_known_field(key, &self.mechanism) {
                    key.clone()
                } else {
                    self.redact_text(key)
                };
                (key, redacted)
            })
            .collect()
    }

    fn redact_capture(&mut self, capture: &Capture) -> Capture {
        let mut out = capture.clone();
        out.host = capture.host.as_deref().map(|h| self.redact_text(h));
        out.clock.machine_id = capture
            .clock
            .machine_id
            .as_deref()
            .map(|id| self.redact_text(id));
        if let (Some(redacted), Some(env)) = (&mut out.environment, &capture.environment) {
            redacted.xdg_runtime_dir = env.xdg_runtime_dir.as_deref().map(|d| self.redact_text(d));
            redacted.wayland_display = env.wayland_display.as_deref().map(|d| self.redact_text(d));
        }
        for (redacted, original) in out.dissectors.iter_mut().zip(&capture.dissectors) {
            redacted.detail = original.detail.as_deref().map(|d| self.redact_text(d));
        }
        for (redacted, original) in out.records.iter_mut().zip(&capture.records) {
            self.mechanism = original.mechanism_id.to_string();
            redacted.member = self.redact_text(&original.member);
            if let (Some(redacted), Some(original)) = (&mut redacted.resource, &original.resource) {
                redacted.kind = self.redact_text(&original.kind);
            }
            redacted.payload = self.redact_native(&original.payload);
        }
        self.mechanism.clear();
        out
    }

    /// What was replaced, and what is left. `text` is every text of the
    /// redacted captures that the redaction reads ([`searched_text`]), in
    /// which what is left is looked for.
    fn report(&self, text: &str) -> RedactionReport {
        let lowered = text.to_ascii_lowercase();
        let held = placeholder_spans(text);
        let left = |learned: &Learned| {
            let (hay, needle) = if learned.kind.without_regard_to_case() {
                (lowered.as_str(), learned.real.to_ascii_lowercase())
            } else {
                (text, learned.real.clone())
            };
            hay.match_indices(&needle)
                .filter(|(at, _)| {
                    held.iter()
                        .all(|(start, end)| at + needle.len() <= *start || end <= at)
                })
                .count()
        };
        let replaced: Vec<KindCount> = Kind::ALL
            .into_iter()
            .filter(|kind| self.replaces(*kind))
            .map(|kind| {
                let of_kind: Vec<&Learned> =
                    self.learned.iter().filter(|l| l.kind == kind).collect();
                // An identifier is a small number, which stands in a
                // capture a thousand times as something else.
                let searchable = !matches!(
                    kind,
                    Kind::UserId | Kind::GroupId | Kind::SessionId | Kind::BusName
                );
                KindCount {
                    kind,
                    placeholder: format!("<{}-ID>", kind.stem()),
                    distinct: of_kind
                        .iter()
                        .map(|l| l.placeholder.as_str())
                        .collect::<std::collections::BTreeSet<_>>()
                        .len(),
                    replacements: self.replacements[slot(kind)],
                    left_inside_longer_words: of_kind
                        .iter()
                        .filter(|l| searchable && l.real.len() >= SHORTEST_BARE_WORD)
                        // A stream's title of one word (`Playback`) is a
                        // word like any other wherever else it stands.
                        .filter(|l| kind != Kind::MediaTitle || l.real.contains(' '))
                        .map(|l| left(l))
                        .sum(),
                }
            })
            .collect();
        let mut kept = KEPT.to_vec();
        if !self.asked.app_ids {
            kept.push(KEPT_APP_IDS);
        }
        RedactionReport {
            left_inside_longer_words: replaced
                .iter()
                .map(|count| count.left_inside_longer_words)
                .sum(),
            replaced,
            kept,
        }
    }
}

/// Every text of a capture that the redaction reads, a line each: The
/// header's host and machine, the two environment values, each dissector's
/// detail, and of each record its member, the kind of its resource and
/// every key, text value and byte value that is text. What a format's own
/// member is called (`host`) is no part of it, and neither is the name of a
/// field the redaction knows (`user`), which is never replaced.
fn searched_text(capture: &Capture, out: &mut String) {
    fn of_native(value: &Native, mechanism: &str, out: &mut String) {
        match value {
            Native::Str(text) => line(text, out),
            Native::Bytes(bytes) => {
                if let Some(text) = text_of_bytes(bytes) {
                    line(text, out);
                }
            }
            Native::List(items) => items
                .iter()
                .for_each(|item| of_native(item, mechanism, out)),
            Native::Map(fields) | Native::OpaqueRes { meta: fields, .. } => {
                for (key, value) in fields {
                    if !is_known_field(key, mechanism) {
                        line(key, out);
                    }
                    of_native(value, mechanism, out);
                }
            }
            _ => {}
        }
    }
    fn line(text: &str, out: &mut String) {
        out.push_str(text);
        out.push('\n');
    }
    let environment = capture.environment.as_ref();
    let header = [
        capture.host.as_deref(),
        capture.clock.machine_id.as_deref(),
        environment.and_then(|e| e.xdg_runtime_dir.as_deref()),
        environment.and_then(|e| e.wayland_display.as_deref()),
    ];
    let details = capture.dissectors.iter().map(|d| d.detail.as_deref());
    for text in header.into_iter().chain(details).flatten() {
        line(text, out);
    }
    for record in &capture.records {
        line(&record.member, out);
        if let Some(resource) = &record.resource {
            line(&resource.kind, out);
        }
        of_native(&record.payload, &record.mechanism_id, out);
    }
}

/// A text or whole-number value as text. Identifiers are recorded as either.
fn scalar_text(value: &Native) -> Option<String> {
    match value {
        Native::Str(text) => Some(text.clone()),
        other => other.as_u64().map(|n| n.to_string()),
    }
}

/// A redacted copy of a capture, and what was replaced in it.
pub(crate) fn redact(capture: &Capture, asked: Asked) -> (Capture, RedactionReport) {
    let mut redactor = Redactor::keyed_for(&[capture], asked);
    redactor.learn_from_capture(capture);
    let redacted = redactor.redact_capture(capture);
    let mut text = String::new();
    searched_text(&redacted, &mut text);
    let report = redactor.report(&text);
    (redacted, report)
}

/// Several captures redacted as one set.
pub(crate) struct RedactedSet {
    /// Each capture, redacted, under its name, redacted the same way.
    pub captures: Vec<(String, Capture)>,
    /// What was replaced across the whole set.
    pub report: RedactionReport,
}

/// A name with every learned value replaced, as a plain file name: The
/// placeholder's angle brackets are dropped, since a shell reads them.
fn redacted_name(redactor: &mut Redactor, name: &str) -> String {
    redactor.redact_text(name).replace(['<', '>'], "")
}

/// Redact captures that belong together, and the names they go by.
///
/// The values are learned from every capture before any is redacted, so a
/// login name one capture shows in a known field is replaced where another
/// has it only in passing, and so the count is of the whole set. One key is
/// derived for the set, from every machine it names, so one real value is
/// one placeholder in all of its files. A machine identifier's placeholder
/// is the one `redact` gives it, in any set.
pub(crate) fn redact_set(named: &[(String, Capture)], asked: Asked) -> RedactedSet {
    let members: Vec<&Capture> = named.iter().map(|(_, capture)| capture).collect();
    let mut redactor = Redactor::keyed_for(&members, asked);
    for (_, capture) in named {
        redactor.learn_from_capture(capture);
    }
    let captures: Vec<(String, Capture)> = named
        .iter()
        .map(|(name, capture)| {
            let redacted = redactor.redact_capture(capture);
            (redacted_name(&mut redactor, name), redacted)
        })
        .collect();
    let mut text = String::new();
    for (name, capture) in &captures {
        text.push_str(name);
        text.push('\n');
        searched_text(capture, &mut text);
    }
    let report = redactor.report(&text);
    RedactedSet { captures, report }
}

/// The report as text for a person.
pub(crate) fn to_text(report: &RedactionReport) -> String {
    use std::fmt::Write;
    let mut out = String::from("Replaced with placeholders:\n");
    let mut left = Vec::new();
    for count in &report.replaced {
        let _ = writeln!(
            out,
            "  {:<28} {:>3} distinct, {:>4} places  ({})",
            count.kind.label(),
            count.distinct,
            count.replacements,
            count.placeholder
        );
        if count.left_inside_longer_words > 0 {
            left.push(format!(
                "{} {}",
                count.kind.label(),
                count.left_inside_longer_words
            ));
        }
    }
    out.push_str("Kept as recorded:\n");
    for kept in &report.kept {
        let _ = writeln!(out, "  {kept}");
    }
    out.push_str("Review the bundle before sending it: It is a best effort, not a guarantee.\n");
    if report.left_inside_longer_words > 0 {
        let _ = writeln!(
            out,
            "\nLOOK THESE OVER: {} place(s) still hold a value that was replaced elsewhere ({}). \
             Each is part of a longer word, or a stream's title of several words outside its own \
             fields, and was left as it is. Search the copy for them before it goes anywhere.",
            report.left_inside_longer_words,
            left.join(", ")
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture;

    /// A capture that holds each kind of private value, in the places the
    /// dissectors put them. None of the values belongs to a real machine.
    const FIXTURE: &str = include_str!("../tests/fixtures/captures/redaction.json");

    const PRIVATE: [&str; 24] = [
        "mlindqvist",
        "otheruser",
        "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
        "/home/mlindqvist",
        ":1.42",
        ":1.107",
        "/run/user/1001",
        "session/_34",
        // The same values in the other spellings they are found in.
        "Mlindqvist",
        "SATURN-DESK",
        "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0",
        "user-1001.slice",
        "user@1001.service",
        "session-4.scope",
        "UID=1001",
        "GID=1001",
        // An output's identifier, a stream's title, and the addresses.
        "7c1d9e42-5b3a-4f08-9a6d-c2e4f6081b35",
        "Evening Mix",
        "a4:5e:60:c1:9b:02",
        "A4:5E:60:C1:9B:02",
        "A4_5E_60_C1_9B_02",
        "192.0.2.20",
        "fe80::a65e:60ff:fec1:9b02",
        "mail.example.org",
    ];

    const HOST: &str = "saturn-desk";

    fn bundle() -> (Capture, RedactionReport, String) {
        let capture = capture::parse(FIXTURE, "redaction.json").unwrap();
        let (redacted, report) = redact(&capture, Asked::default());
        let text = serde_json::to_string_pretty(&redacted).unwrap();
        (redacted, report, text)
    }

    fn count(report: &RedactionReport, kind: Kind) -> &KindCount {
        report.replaced.iter().find(|c| c.kind == kind).unwrap()
    }

    #[test]
    fn the_fixture_holds_every_kind_before_and_none_after() {
        for private in PRIVATE {
            assert!(FIXTURE.contains(private), "the fixture lost {private}");
        }
        assert!(FIXTURE.matches(HOST).count() > 3);
        let (_, report, text) = bundle();
        for private in PRIVATE {
            assert!(!text.contains(private), "{private} is still in the bundle");
        }
        // The host name is gone everywhere it stood alone. It is left in the
        // one application name that only contains it.
        assert_eq!(text.matches(HOST).count(), 1);
        assert!(text.contains("saturn-deskbar"));
        // The fixture lists no window, so the two kinds that are a
        // window's are found in none of it.
        for kind in Kind::ALL
            .into_iter()
            .filter(|kind| !matches!(kind, Kind::WindowTitle | Kind::AppId))
        {
            let counted = count(&report, kind);
            assert!(counted.distinct > 0, "{kind:?}");
            assert!(counted.replacements > 0, "{kind:?}");
        }
    }

    /// The placeholder a value of the fixture has, by the fixture's key.
    fn placeholder(kind: Kind, real: &str) -> String {
        let capture = capture::parse(FIXTURE, "redaction.json").unwrap();
        let key = placeholder_key(&[&capture]);
        format!(
            "<{}-{}>",
            kind.stem(),
            &tag_of(kind, real, &key)[..TAG_DIGITS]
        )
    }

    /// The placeholder a value has in a bundle of `capture`.
    fn placeholder_in(capture: &Capture, kind: Kind, real: &str) -> String {
        let key = placeholder_key(&[capture]);
        format!(
            "<{}-{}>",
            kind.stem(),
            &tag_of(kind, real, &key)[..TAG_DIGITS]
        )
    }

    fn is_placeholder(text: &str, kind: Kind) -> bool {
        text.strip_prefix(&format!("<{}-", kind.stem()))
            .and_then(|rest| rest.strip_suffix('>'))
            .is_some_and(|tag| {
                tag.len() >= TAG_DIGITS && tag.bytes().all(|b| b.is_ascii_hexdigit())
            })
    }

    #[test]
    fn one_real_value_always_becomes_the_same_placeholder() {
        let (redacted, report, text) = bundle();
        // The login name is in logind's record, in the PipeWire core object
        // and inside a path, and reads the same in all three.
        assert_eq!(count(&report, Kind::LoginName).distinct, 2);
        let (first, second) = (
            placeholder(Kind::LoginName, "mlindqvist"),
            placeholder(Kind::LoginName, "otheruser"),
        );
        assert_ne!(first, second);
        assert!(text.contains(&first) && text.contains(&second));
        assert_eq!(text.matches("<user-").count(), {
            text.matches(&first).count() + text.matches(&second).count()
        });

        let owners: Vec<String> = redacted
            .records
            .iter()
            .filter(|r| r.mechanism_id == "portal")
            .filter_map(|r| r.field("owner").and_then(Native::as_str))
            .map(str::to_owned)
            .collect();
        // Two records name the frontend's connection, one names a backend's.
        let (frontend, backend) = (
            placeholder(Kind::BusName, ":1.42"),
            placeholder(Kind::BusName, ":1.107"),
        );
        assert_ne!(frontend, backend);
        assert_eq!(owners, [frontend.clone(), backend, frontend]);
        assert!(
            owners
                .iter()
                .all(|owner| is_placeholder(owner, Kind::BusName))
        );
    }

    /// The fixture as another machine took it: Everything alike but the
    /// machine identifier.
    fn on_another_machine() -> Capture {
        let mut capture = capture::parse(FIXTURE, "redaction.json").unwrap();
        capture.clock.machine_id = Some("a0b1c2d3e4f5061728394a5b6c7d8e9f".to_owned());
        capture
    }

    #[test]
    fn two_machines_bundled_apart_never_share_a_machine_placeholder() {
        let here = capture::parse(FIXTURE, "redaction.json").unwrap();
        let there = on_another_machine();
        let (here_redacted, _) = redact(&here, Asked::default());
        let (there_redacted, _) = redact(&there, Asked::default());
        let (here_id, there_id) = (
            here_redacted.clock.machine_id.clone().unwrap(),
            there_redacted.clock.machine_id.clone().unwrap(),
        );
        assert!(is_placeholder(&here_id, Kind::MachineId), "{here_id}");
        assert!(is_placeholder(&there_id, Kind::MachineId), "{there_id}");
        // Numbered afresh in each file, both were `<machine-id-1>`.
        assert_ne!(here_id, there_id);

        // The same user identifier on two machines is two users, and reads
        // as two.
        let uid = |capture: &Capture| {
            capture
                .environment
                .as_ref()
                .and_then(|e| e.xdg_runtime_dir.clone())
                .unwrap()
        };
        assert_ne!(uid(&here_redacted), uid(&there_redacted));
        assert_eq!(
            here.environment.as_ref().unwrap().xdg_runtime_dir,
            there.environment.as_ref().unwrap().xdg_runtime_dir
        );
    }

    #[test]
    fn one_machine_bundled_twice_reads_alike_and_as_it_does_in_a_set() {
        let whole = capture::parse(FIXTURE, "redaction.json").unwrap();
        // Another capture of the same machine, which holds less.
        let mut later = whole.clone();
        later.records.truncate(later.records.len() / 2);
        later.timestamp = Some("2026-11-27T10:00:00+00:00".to_owned());

        let (first, _) = redact(&whole, Asked::default());
        let (second, _) = redact(&later, Asked::default());
        assert_eq!(first.clock.machine_id, second.clock.machine_id);
        assert_eq!(first.host, second.host);
        for (a, b) in first.records.iter().zip(&second.records) {
            assert_eq!(a.payload.to_text(), b.payload.to_text());
        }

        // A set of one is the bundle, and a set of both is both bundles.
        let set = redact_set(
            &[
                ("a.json".to_owned(), whole.clone()),
                ("b.json".to_owned(), later),
            ],
            Asked::default(),
        );
        assert_eq!(
            serde_json::to_string(&set.captures[0].1).unwrap(),
            serde_json::to_string(&first).unwrap()
        );
        assert_eq!(
            serde_json::to_string(&set.captures[1].1).unwrap(),
            serde_json::to_string(&second).unwrap()
        );

        // In a set with another machine, the machine keeps the placeholder
        // it has everywhere, and the two machines stay apart.
        let mixed = redact_set(
            &[
                ("a.json".to_owned(), whole),
                ("c.json".to_owned(), on_another_machine()),
            ],
            Asked::default(),
        );
        assert_eq!(mixed.captures[0].1.clock.machine_id, first.clock.machine_id);
        assert_ne!(
            mixed.captures[0].1.clock.machine_id,
            mixed.captures[1].1.clock.machine_id
        );
        assert_eq!(count(&mixed.report, Kind::MachineId).distinct, 2);
        // One login name is one placeholder in every file of a set.
        let login = |capture: &Capture| {
            capture
                .records
                .iter()
                .find_map(|r| r.field("user").and_then(Native::as_str).map(str::to_owned))
                .unwrap()
        };
        assert_eq!(login(&mixed.captures[0].1), login(&mixed.captures[1].1));
    }

    #[test]
    fn a_tag_is_keyed_so_that_a_guess_cannot_be_checked() {
        let capture = capture::parse(FIXTURE, "redaction.json").unwrap();
        let key = placeholder_key(&[&capture]);
        let (_, _, text) = bundle();
        // The key is not in the bundle, and neither is what it is made from.
        assert_eq!(key.len(), 64);
        assert!(!text.contains(&key));
        assert!(!text.contains(capture.clock.machine_id.as_deref().unwrap()));

        // A tag is not the plain digest of its value: That would be the same
        // for user 1001 in every bundle anybody published.
        let keyed = tag_of(Kind::UserId, "1001", &key);
        assert_ne!(keyed, crate::fingerprint::sha256_hex(b"1001"));
        assert_ne!(
            keyed,
            tag_of(
                Kind::UserId,
                "1001",
                &placeholder_key(&[&on_another_machine()])
            )
        );
        // The kind is part of it, so a login name spelled like a host name
        // is not the same placeholder.
        assert_ne!(
            tag_of(Kind::LoginName, "saturn", &key)[..TAG_DIGITS],
            tag_of(Kind::HostName, "saturn", &key)[..TAG_DIGITS]
        );
        // A machine identifier is keyed with itself alone.
        assert_eq!(
            tag_of(Kind::MachineId, "0f1e2d3c4b5a69788796a5b4c3d2e1f0", &key),
            tag_of(
                Kind::MachineId,
                "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
                "another key"
            )
        );

        // A capture that names no machine is keyed by what it holds, so two
        // such captures share nothing.
        let mut unnamed = capture.clone();
        unnamed.clock.machine_id = None;
        let mut other = unnamed.clone();
        other.timestamp = Some("2026-11-27T10:00:00+00:00".to_owned());
        assert_ne!(placeholder_key(&[&unnamed]), placeholder_key(&[&other]));
        assert_ne!(placeholder_key(&[&unnamed]), key);
    }

    #[test]
    fn two_values_whose_tags_begin_alike_get_longer_tags_and_stay_apart() {
        let capture = capture::parse(FIXTURE, "redaction.json").unwrap();
        let mut redactor = Redactor::keyed_for(&[&capture], Asked::default());
        let first = redactor.learn(Kind::BusName, ":1.42");
        // As if another value had already been given the tag this one begins
        // with.
        let clash = format!(
            "<bus-{}>",
            &tag_of(Kind::BusName, ":1.43", &redactor.key)[..TAG_DIGITS]
        );
        redactor.learned.push(Learned {
            kind: Kind::BusName,
            real: ":9.99".to_owned(),
            placeholder: clash.clone(),
        });
        let second = redactor.learn(Kind::BusName, ":1.43");
        assert_ne!(second, clash);
        assert_ne!(second, first);
        assert_eq!(second.len(), clash.len() + 2);
        assert!(second.starts_with(clash.trim_end_matches('>')));
        // Asked again, a value has the placeholder it was given.
        assert_eq!(redactor.learn(Kind::BusName, ":1.43"), second);
    }

    #[test]
    fn a_bundle_is_still_a_capture() {
        let (_, _, text) = bundle();
        assert!(capture::parse(&text, "bundle").is_ok());
    }

    #[test]
    fn a_name_inside_a_longer_word_is_left_and_counted() {
        let (text, n) = replace_bounded("sam samuel sam.txt", "sam", "<user-1>", Bounds::WORD);
        assert_eq!(text, "<user-1> samuel <user-1>.txt");
        assert_eq!(n, 2);
        // Set off by hyphens it is still the name, and is replaced.
        let (text, n) = replace_bounded("pipewire-sam-960", "sam", "<user-1>", Bounds::WORD);
        assert_eq!((text.as_str(), n), ("pipewire-<user-1>-960", 1));

        let (_, report, _) = bundle();
        // The fixture has an application named after the host.
        assert_eq!(count(&report, Kind::HostName).left_inside_longer_words, 1);
    }

    #[test]
    fn a_bus_name_is_told_from_text_that_only_looks_like_one() {
        assert_eq!(bus_names_in(":1.42"), [":1.42"]);
        assert_eq!(
            bus_names_in("the owner :1.42 and (:1.107) did not answer :1.9."),
            [":1.42", ":1.107", ":1.9"]
        );
        for text in [
            "org.freedesktop.portal.Desktop",
            ":1.",
            "12:30.5",
            "2026-11-19T10:31:05.512004117+00:00",
            "scale:1.5",
            "::1.5",
            ":1.2.3",
            ":1.2x",
        ] {
            assert_eq!(bus_names_in(text), [""; 0], "{text}");
        }
        let (text, n) = replace_bounded(
            ":1.4 :1.42",
            ":1.4",
            "<bus-1>",
            Bounds::WORD.ending(not_a_digit),
        );
        assert_eq!((text.as_str(), n), ("<bus-1> :1.42", 1));
    }

    #[test]
    fn the_report_lists_every_kind_even_when_none_was_found() {
        let mut capture = capture::parse(FIXTURE, "x").unwrap();
        capture.records.clear();
        capture.host = None;
        capture.clock.machine_id = None;
        capture.environment = None;
        capture.dissectors.clear();
        let (_, report) = redact(&capture, Asked::default());
        // Every kind that is replaced without being asked for.
        assert_eq!(report.replaced.len(), 15);
        assert_eq!(report.left_inside_longer_words, 0);
        assert!(!to_text(&report).contains("LOOK THESE OVER"));
        assert!(report.replaced.iter().all(|c| c.distinct == 0));
        assert!(to_text(&report).contains("bus unique names"));
        assert_ne!(report.kept.len(), 0);
    }

    /// A capture of a window, with the three windows its compositor listed:
    /// The animation's own, an editor and a terminal.
    const WINDOWS: &str = include_str!("../tests/fixtures/captures/cosmic-window-capture.json");

    fn titles_of(capture: &Capture) -> Vec<String> {
        capture
            .records
            .iter()
            .filter(|r| r.member == "toplevel.title")
            .filter_map(|r| r.field("title").and_then(Native::as_str))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_titles_of_the_windows_a_capture_lists_are_replaced_and_its_app_ids_kept() {
        let capture = capture::parse(WINDOWS, "window").unwrap();
        assert_eq!(
            titles_of(&capture),
            [
                "notes.txt",
                "dsido screen animate",
                "tester@example-cosmic: ~"
            ]
        );
        let (redacted, report) = redact(&capture, Asked::default());
        let text = serde_json::to_string(&redacted).unwrap();
        let titles = titles_of(&redacted);
        // What two other programs were showing is gone, and the toolkit's
        // own window is still told from them.
        assert!(is_placeholder(&titles[0], Kind::WindowTitle), "{titles:?}");
        assert_eq!(titles[1], "dsido screen animate");
        assert!(is_placeholder(&titles[2], Kind::WindowTitle), "{titles:?}");
        assert_ne!(titles[0], titles[2]);
        assert!(!text.contains("notes.txt"));
        assert!(!text.contains("tester@"));
        let counted = count(&report, Kind::WindowTitle);
        assert_eq!((counted.distinct, counted.replacements), (2, 2));
        assert_eq!(counted.placeholder, "<title-ID>");

        // Application identifiers name programs, and stay unless asked for.
        assert!(text.contains("org.example.Editor"));
        assert!(report.replaced.iter().all(|c| c.kind != Kind::AppId));
        assert!(
            report
                .kept
                .iter()
                .any(|kept| kept.contains("--redact-app-ids")),
            "{:?}",
            report.kept
        );
        let said = to_text(&report);
        assert!(said.contains("window titles"), "{said}");
        assert!(
            said.contains("application identifiers of the windows"),
            "{said}"
        );
        assert!(capture::parse(&serde_json::to_string_pretty(&redacted).unwrap(), "b").is_ok());
    }

    #[test]
    fn application_identifiers_are_replaced_when_asked_for_and_the_toolkits_own_never() {
        let capture = capture::parse(WINDOWS, "window").unwrap();
        let (redacted, report) = redact(&capture, Asked { app_ids: true });
        let text = serde_json::to_string(&redacted).unwrap();
        assert!(!text.contains("org.example.Editor"));
        assert!(!text.contains("org.example.Terminal"));
        let counted = count(&report, Kind::AppId);
        assert_eq!((counted.distinct, counted.replacements), (2, 2));
        assert!(
            report
                .kept
                .iter()
                .all(|kept| !kept.contains("--redact-app-ids"))
        );
        // The window that was captured is the animation's, and still reads
        // as that in the record of the source and in what was asked for.
        let source = redacted
            .records
            .iter()
            .find(|r| r.member == "create_source")
            .unwrap();
        for key in ["app_id", "asked_for"] {
            assert_eq!(
                source.field(key).and_then(Native::as_str),
                Some("dsido-screen-animate"),
                "{key}"
            );
        }
        assert_eq!(
            source.field("title").and_then(Native::as_str),
            Some("dsido screen animate")
        );
    }

    #[test]
    fn a_window_asked_for_by_its_title_has_that_title_replaced_wherever_it_stands() {
        let mut capture = capture::parse(WINDOWS, "window").unwrap();
        let source = capture
            .records
            .iter_mut()
            .find(|r| r.member == "create_source")
            .unwrap();
        // As if the terminal had been captured, named by its title.
        source.payload = Native::Map(vec![
            ("source".to_owned(), Native::Str("toplevel".to_owned())),
            ("asked_for".to_owned(), Native::Str("notes.txt".to_owned())),
            ("title".to_owned(), Native::Str("notes.txt".to_owned())),
            (
                "app_id".to_owned(),
                Native::Str("org.example.Editor".to_owned()),
            ),
        ]);
        capture.dissectors[0].detail =
            Some("no window is named `notes.txt` among those listed".to_owned());
        // A window titled with the word a placeholder begins with.
        let mut titled = capture.records[0].clone();
        titled.member = "toplevel.title".to_owned();
        titled.payload = Native::Map(vec![("title".to_owned(), Native::Str("title".to_owned()))]);
        capture.records.push(titled);

        let (redacted, report) = redact(&capture, Asked::default());
        let text = serde_json::to_string(&redacted).unwrap();
        assert!(!text.contains("notes.txt"), "{text}");
        let source = redacted
            .records
            .iter()
            .find(|r| r.member == "create_source")
            .unwrap();
        let (asked_for, title) = (
            source.field("asked_for").and_then(Native::as_str).unwrap(),
            source.field("title").and_then(Native::as_str).unwrap(),
        );
        assert_eq!(asked_for, title);
        assert!(is_placeholder(title, Kind::WindowTitle));
        assert!(
            redacted.dissectors[0]
                .detail
                .as_deref()
                .unwrap()
                .contains(title)
        );
        // No placeholder was cut into by the title `title`.
        assert!(!text.contains("<<"), "{text}");
        assert_eq!(count(&report, Kind::WindowTitle).distinct, 3);
    }

    #[test]
    fn a_title_in_a_record_that_lists_no_window_is_not_taken_for_one() {
        // The witness's own record of its window has a title too.
        let mut capture = capture::parse(WINDOWS, "window").unwrap();
        capture
            .records
            .retain(|r| !r.member.starts_with("toplevel"));
        let mut own = capture.records[0].clone();
        own.mechanism_id = "input-witness".into();
        own.member = "window_requested".to_owned();
        own.payload = Native::Map(vec![(
            "title".to_owned(),
            Native::Str("a title of another record".to_owned()),
        )]);
        capture.records.push(own);
        let (redacted, _) = redact(&capture, Asked::default());
        assert!(
            serde_json::to_string(&redacted)
                .unwrap()
                .contains("a title of another record")
        );
    }

    /// The records of one mechanism of the fixture and nothing else, which
    /// is the capture a command that runs one dissector writes.
    fn only(mechanism: &str) -> Capture {
        let mut capture = capture::parse(FIXTURE, "redaction.json").unwrap();
        capture.records.retain(|r| r.mechanism_id == mechanism);
        capture.dissectors.retain(|d| d.mechanism_id == mechanism);
        capture
    }

    /// A capture with one record of the fixture's first mechanism, holding
    /// `payload`.
    fn holding(payload: Native) -> Capture {
        let mut capture = capture::parse(FIXTURE, "redaction.json").unwrap();
        capture.records.truncate(1);
        capture.records[0].payload = payload;
        capture.dissectors.clear();
        capture
    }

    fn text_field(key: &str, value: &str) -> (String, Native) {
        (key.to_owned(), Native::Str(value.to_owned()))
    }

    /// Every text value of a capture's payloads that is under `key`.
    fn values_of(capture: &Capture, key: &str) -> Vec<String> {
        fn walk(value: &Native, key: &str, out: &mut Vec<String>) {
            match value {
                Native::Map(fields) => {
                    for (name, value) in fields {
                        if name == key {
                            out.push(value.to_text());
                        }
                        walk(value, key, out);
                    }
                }
                Native::List(items) => items.iter().for_each(|item| walk(item, key, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for record in &capture.records {
            walk(&record.payload, key, &mut out);
        }
        out
    }

    #[test]
    fn a_login_in_a_path_with_escaped_slashes_is_learned_from_that_path_alone() {
        // What `dsisee wayland diagnose --out` writes: No logind record and
        // no PipeWire client names the user, only the compositor's own
        // answer, in which every slash is escaped.
        let capture = only("compositor-identity");
        let before = serde_json::to_string(&capture).unwrap();
        assert!(
            before.contains(r"\\/home\\/mlindqvist\\/.config"),
            "{before}"
        );
        assert_eq!(before.matches("mlindqvist").count(), 1);

        let (redacted, report) = redact(&capture, Asked::default());
        let after = serde_json::to_string(&redacted).unwrap();
        assert!(!after.contains("mlindqvist"), "{after}");
        let home = placeholder(Kind::HomeDirectory, "/home/mlindqvist");
        // The rest of the answer is spelled as the program spelled it.
        assert!(
            values_of(&redacted, "raw_output")
                .iter()
                .any(|raw| raw.contains(&format!(r#""{home}\/.config\/sway\/config""#))),
            "{after}"
        );
        assert_eq!(count(&report, Kind::HomeDirectory).replacements, 1);
        assert_eq!(count(&report, Kind::LoginName).distinct, 1);
    }

    #[test]
    fn a_text_with_plain_and_escaped_slashes_keeps_its_spelling_and_loses_the_home() {
        let capture = holding(Native::Map(vec![text_field(
            "raw_output",
            r"see /etc/sway/config and \/home\/ab\/.config and \\/home\\/ab\\/x",
        )]));
        let (redacted, _) = redact(&capture, Asked::default());
        let raw = values_of(&redacted, "raw_output").remove(0);
        let home = placeholder(Kind::HomeDirectory, "/home/ab");
        // The login is too short to be replaced as a bare word, so it is
        // the escaped spelling of its home that hides it.
        assert_eq!(
            raw,
            format!(r"see /etc/sway/config and {home}\/.config and {home}\\/x")
        );
    }

    #[test]
    fn a_login_and_a_host_are_replaced_in_any_case_under_one_placeholder() {
        let (redacted, report, text) = bundle();
        let (login, host) = (
            placeholder(Kind::LoginName, "mlindqvist"),
            placeholder(Kind::HostName, HOST),
        );
        assert_eq!(
            values_of(&redacted, "node.description"),
            [format!("{login} on {host}")]
        );
        assert!(!text.to_lowercase().contains("mlindqvist"));
        // The host in upper case is the host, and no second one.
        assert_eq!(count(&report, Kind::HostName).distinct, 1);
        let (text, n) = replace_bounded(
            "Sam SAM sam Samuel",
            "sam",
            "<user-1>",
            Bounds::WORD.in_any_case(),
        );
        assert_eq!((text.as_str(), n), ("<user-1> <user-1> <user-1> Samuel", 3));
    }

    #[test]
    fn a_home_under_users_is_replaced_and_a_shared_directory_is_nobodys() {
        let capture = holding(Native::Map(vec![
            text_field("a", "/Users/tkarlsson/Library/Caches/x"),
            text_field("c", "/usr/share/root/x and /Users/Shared/x"),
            text_field("d", "Tkarlsson's window"),
        ]));
        let (redacted, report) = redact(&capture, Asked::default());
        let (home, login) = (
            placeholder(Kind::HomeDirectory, "/Users/tkarlsson"),
            placeholder(Kind::LoginName, "tkarlsson"),
        );
        assert_eq!(
            values_of(&redacted, "a"),
            [format!("{home}/Library/Caches/x")]
        );
        assert_eq!(
            values_of(&redacted, "c"),
            ["/usr/share/root/x and /Users/Shared/x"]
        );
        assert_eq!(values_of(&redacted, "d"), [format!("{login}'s window")]);
        assert_eq!(count(&report, Kind::HomeDirectory).distinct, 1);
        assert_eq!(count(&report, Kind::LoginName).distinct, 1);
    }

    /// The superuser in every place the redaction learns a value from, beside
    /// a user of the machine in the same places.
    fn with_the_superuser() -> Capture {
        let mut capture = holding(Native::Map(vec![
            text_field("user", "root"),
            text_field("application.process.user", "Root"),
            ("uid".to_owned(), Native::U32(0)),
            ("gid".to_owned(), Native::U32(0)),
            ("effective_uid".to_owned(), Native::U32(0)),
            (
                "groups".to_owned(),
                Native::List(vec![Native::U32(0), Native::U32(995)]),
            ),
            text_field("pipewire.sec.uid", "0"),
            text_field("config", "read from /root/.config/pipewire by root"),
            text_field("escaped", r"\/root\/x and \/home\/root\/y"),
            text_field(
                "units",
                "user-0.slice user@0.service /run/user/0 UID=0 GID=0",
            ),
            text_field("protocol", "wlroots 0.19, root_window and chroot"),
            text_field("other", "tkarlsson in /home/tkarlsson, UID=1003 GID=1003"),
        ]));
        capture.dissectors.clear();
        capture.host = None;
        capture.clock.machine_id = None;
        capture.environment = None;
        capture
    }

    #[test]
    fn the_superuser_is_kept_wherever_it_stands_and_said_to_be() {
        let capture = with_the_superuser();
        let (redacted, report) = redact(&capture, Asked::default());
        // Every value of the superuser's is as it was recorded, a number
        // still a number.
        for key in [
            "user",
            "application.process.user",
            "uid",
            "gid",
            "effective_uid",
            "pipewire.sec.uid",
            "config",
            "escaped",
            "units",
            "protocol",
        ] {
            let written = |capture: &Capture| {
                capture.records[0]
                    .field(key)
                    .map(|value| serde_json::to_string(value).unwrap())
            };
            assert_eq!(written(&redacted), written(&capture), "{key}");
        }
        let groups = redacted.records[0]
            .field("groups")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(groups[0].as_u64(), Some(0));
        assert_eq!(
            groups[1].as_str(),
            Some(placeholder_in(&capture, Kind::GroupId, "995").as_str())
        );
        // The user beside it is replaced as ever.
        assert_eq!(
            values_of(&redacted, "other"),
            [format!(
                "{} in {}, UID={} GID={}",
                placeholder_in(&capture, Kind::LoginName, "tkarlsson"),
                placeholder_in(&capture, Kind::HomeDirectory, "/home/tkarlsson"),
                placeholder_in(&capture, Kind::UserId, "1003"),
                placeholder_in(&capture, Kind::GroupId, "1003"),
            )]
        );
        // Nothing of the superuser's was counted: One login, one user
        // identifier, two groups, one home.
        for (kind, distinct) in [
            (Kind::LoginName, 1),
            (Kind::UserId, 1),
            (Kind::GroupId, 2),
            (Kind::HomeDirectory, 1),
        ] {
            assert_eq!(count(&report, kind).distinct, distinct, "{kind:?}");
        }
        assert!(
            report
                .kept
                .iter()
                .any(|kept| kept.contains("the superuser") && kept.contains("/dev/uinput")),
            "{:?}",
            report.kept
        );
    }

    #[test]
    fn the_superusers_name_inside_a_longer_word_is_not_counted_as_left() {
        let (_, report) = redact(&with_the_superuser(), Asked::default());
        // `wlroots`, `root_window` and `chroot` hold the name, which was
        // counted as a login left behind while the name was replaced.
        assert_eq!(report.left_inside_longer_words, 0);
        assert!(!to_text(&report).contains("LOOK THESE OVER"));
        // The same in a set, where another capture names the superuser.
        let set = redact_set(
            &[
                ("a.json".to_owned(), with_the_superuser()),
                ("b.json".to_owned(), only("pipewire-graph")),
            ],
            Asked::default(),
        );
        assert_eq!(
            count(&set.report, Kind::LoginName).left_inside_longer_words,
            0
        );
    }

    #[test]
    fn addresses_are_replaced_by_their_shape_and_what_looks_like_one_is_kept() {
        let (redacted, report, text) = bundle();
        // One device in three spellings is one address.
        let mac = count(&report, Kind::MacAddress);
        assert_eq!((mac.distinct, mac.replacements), (1, 3));
        let mac = placeholder(Kind::MacAddress, "a4:5e:60:c1:9b:02");
        assert_eq!(values_of(&redacted, "phys")[3], mac);
        assert_eq!(values_of(&redacted, "api.bluez5.address"), [mac.as_str()]);
        assert!(text.contains(&format!("bluez_output.{mac}.1")));
        for (kind, key) in [
            (Kind::Ipv4Address, "rtp.destination.ip"),
            (Kind::Ipv6Address, "rtp.source.ip"),
        ] {
            let value = values_of(&redacted, key).remove(0);
            assert!(is_placeholder(&value, kind), "{value}");
            let counted = count(&report, kind);
            assert_eq!((counted.distinct, counted.replacements), (1, 1), "{kind:?}");
        }
        // The address is gone and the name beside it is not a kind.
        let author = values_of(&redacted, "module.author").remove(0);
        let mail = placeholder(Kind::MailAddress, "ada.example@mail.example.org");
        assert_eq!(author, format!("Ada Example <{mail}>"));

        // A version of four numbers, the kernel's names for a USB port and
        // a PCI device, a unit's name and the time are not addresses.
        assert_eq!(values_of(&redacted, "library.version"), ["1.4.2.1"]);
        for kept in [
            "usb-0000:00:14.0-2/input0",
            "/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/0003:046D:C077.0001/input/input5",
            "2026-11-19T10:31:05.512004117+00:00",
            "sway version 1.10.1",
            ".service",
        ] {
            assert!(text.contains(kept), "{kept}");
        }
        assert_eq!(redacted.clock.boot_id, only("logind").clock.boot_id);
    }

    #[test]
    fn the_machine_identifier_is_replaced_in_upper_case_and_as_a_uuid() {
        let (redacted, report, text) = bundle();
        let machine = redacted.clock.machine_id.clone().unwrap();
        assert_eq!(values_of(&redacted, "machine.uuid"), [machine.as_str()]);
        assert!(!text.to_lowercase().contains("0f1e2d3c"));
        // Three spellings, one machine.
        assert_eq!(count(&report, Kind::MachineId).distinct, 1);
        // Learned from the other spelling alone, it has the same tag.
        let capture = holding(Native::Map(vec![text_field(
            "application.process.machine-id",
            "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0",
        )]));
        let (redacted, _) = redact(&capture, Asked::default());
        assert_eq!(
            values_of(&redacted, "application.process.machine-id"),
            [machine]
        );
    }

    #[test]
    fn a_private_value_that_is_a_key_is_replaced_like_one_that_is_a_value() {
        let (redacted, _, _) = bundle();
        let overrides = values_of(&redacted, "config.overrides").remove(0);
        let home = placeholder(Kind::HomeDirectory, "/home/mlindqvist");
        assert_eq!(
            overrides,
            format!("{{{home}/.config/pipewire/filter.conf: loaded}}")
        );
        let capture = holding(Native::Map(vec![
            text_field("user", "mlindqvist"),
            text_field(":1.42", "a bus name"),
            text_field("mlindqvist", "a login"),
        ]));
        let (redacted, _) = redact(&capture, Asked::default());
        let Native::Map(fields) = &redacted.records[0].payload else {
            panic!("the payload is no map");
        };
        // The name of a field the redaction knows is not a value.
        assert_eq!(fields[0].0, "user");
        assert!(is_placeholder(&fields[1].0, Kind::BusName), "{fields:?}");
        assert!(is_placeholder(&fields[2].0, Kind::LoginName), "{fields:?}");
    }

    #[test]
    fn a_streams_title_is_replaced_in_its_own_fields_and_only_there() {
        let (redacted, report, _) = bundle();
        let title = values_of(&redacted, "media.name").remove(0);
        assert!(is_placeholder(&title, Kind::MediaTitle), "{title}");
        let counted = count(&report, Kind::MediaTitle);
        assert_eq!((counted.distinct, counted.replacements), (1, 1));

        let capture = holding(Native::Map(vec![
            text_field("media.name", "Playback"),
            text_field("media.title", "Evening Mix"),
            text_field("window.title", "Evening Mix"),
            text_field("media.category", "Playback"),
            text_field("node.description", "now playing: Evening Mix"),
        ]));
        let (redacted, report) = redact(&capture, Asked::default());
        let (title, window) = (
            values_of(&redacted, "media.title").remove(0),
            values_of(&redacted, "window.title").remove(0),
        );
        assert!(is_placeholder(&title, Kind::MediaTitle));
        assert_eq!(title, window);
        // A title is not taken out of the rest. Where one of several words
        // was left is counted; one that is a single word is a word like
        // any other there.
        assert_eq!(values_of(&redacted, "media.category"), ["Playback"]);
        assert_eq!(
            values_of(&redacted, "node.description"),
            ["now playing: Evening Mix"]
        );
        assert_eq!(count(&report, Kind::MediaTitle).left_inside_longer_words, 1);
        assert!(to_text(&report).contains("LOOK THESE OVER: 1 place(s)"));
    }

    #[test]
    fn bytes_that_are_text_are_redacted_and_other_bytes_are_kept() {
        let other = vec![0_u8, 159, 146, 150, 47, 104, 111, 109, 101, 47, 0];
        let capture = holding(Native::Map(vec![
            (
                "content_kept".to_owned(),
                Native::Bytes(b"cd /home/mlindqvist/notes\n".to_vec()),
            ),
            ("device".to_owned(), Native::Bytes(other.clone())),
            ("empty".to_owned(), Native::Bytes(Vec::new())),
        ]));
        let (redacted, _) = redact(&capture, Asked::default());
        let Native::Map(fields) = &redacted.records[0].payload else {
            panic!("the payload is no map");
        };
        let home = placeholder(Kind::HomeDirectory, "/home/mlindqvist");
        let (Native::Bytes(text), Native::Bytes(kept), Native::Bytes(empty)) =
            (&fields[0].1, &fields[1].1, &fields[2].1)
        else {
            panic!("a byte value became another kind of value: {fields:?}");
        };
        assert_eq!(
            String::from_utf8(text.clone()).unwrap(),
            format!("cd {home}/notes\n")
        );
        assert_eq!(*kept, other);
        assert_eq!(empty.as_slice(), [0_u8; 0]);
    }

    #[test]
    fn identifiers_inside_unit_names_and_a_bus_name_inside_a_sentence_are_replaced() {
        let (redacted, _, _) = bundle();
        let (uid, gid, session, bus) = (
            placeholder(Kind::UserId, "1001"),
            placeholder(Kind::GroupId, "1001"),
            placeholder(Kind::SessionId, "4"),
            placeholder(Kind::BusName, ":1.107"),
        );
        assert_eq!(
            values_of(&redacted, "systemd.unit"),
            [format!("user@{uid}.service")]
        );
        assert_eq!(
            values_of(&redacted, "systemd.slice"),
            [format!("user-{uid}.slice")]
        );
        assert_eq!(
            values_of(&redacted, "systemd.scope"),
            [format!("session-{session}.scope")]
        );
        assert_eq!(
            values_of(&redacted, "last.error"),
            [format!(
                "the connection {bus} did not answer (UID={uid} GID={gid})"
            )]
        );
        // Learned from the unit's name alone, where nothing else names it.
        let capture = holding(Native::Map(vec![text_field(
            "unit",
            "session-c7.scope of user-1003.slice",
        )]));
        let (redacted, _) = redact(&capture, Asked::default());
        assert_eq!(
            values_of(&redacted, "unit"),
            [format!(
                "session-{}.scope of user-{}.slice",
                placeholder(Kind::SessionId, "c7"),
                placeholder(Kind::UserId, "1003")
            )]
        );
    }

    #[test]
    fn a_records_member_and_the_kind_of_its_resource_are_replaced_too() {
        let mut capture = holding(Native::Map(Vec::new()));
        capture.records[0].member = "properties of mlindqvist".to_owned();
        capture.records[0].resource = Some(crate::record::Resource {
            kind: "/home/tkarlsson/socket".to_owned(),
            id: 1,
            phase: crate::record::Phase::Updated,
        });
        capture.records.push(capture.records[0].clone());
        capture.records[1].payload = Native::Map(vec![text_field("user", "mlindqvist")]);
        let (redacted, _) = redact(&capture, Asked::default());
        assert_eq!(
            redacted.records[0].member,
            format!(
                "properties of {}",
                placeholder(Kind::LoginName, "mlindqvist")
            )
        );
        assert_eq!(
            redacted.records[0].resource.as_ref().unwrap().kind,
            format!(
                "{}/socket",
                placeholder(Kind::HomeDirectory, "/home/tkarlsson")
            )
        );
        // The members the toolkit writes hold no value and stay.
        let (redacted, _, _) = bundle();
        let original = capture::parse(FIXTURE, "redaction.json").unwrap();
        for (after, before) in redacted.records.iter().zip(&original.records) {
            assert_eq!(after.member, before.member);
        }
    }

    #[test]
    fn the_identifier_kwin_gives_an_output_is_replaced_in_that_mechanisms_records_only() {
        let (redacted, report, _) = bundle();
        let uuid = values_of(&redacted, "uuid").remove(0);
        assert!(is_placeholder(&uuid, Kind::OutputId), "{uuid}");
        let counted = count(&report, Kind::OutputId);
        assert_eq!((counted.distinct, counted.replacements), (1, 1));
        // The same word in another mechanism's record is whatever that
        // mechanism means by it.
        let capture = holding(Native::Map(vec![text_field(
            "uuid",
            "1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed",
        )]));
        assert_ne!(capture.records[0].mechanism_id, OUTPUT_DEVICE_MECHANISM);
        let (redacted, _) = redact(&capture, Asked::default());
        assert_eq!(
            values_of(&redacted, "uuid"),
            ["1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed"]
        );
    }

    #[test]
    fn who_the_instrument_runs_as_and_every_group_identifier_are_replaced() {
        let (redacted, report, _) = bundle();
        let (uid, gid) = (
            placeholder(Kind::UserId, "1001"),
            placeholder(Kind::GroupId, "1001"),
        );
        assert_eq!(values_of(&redacted, "effective_uid"), [uid]);
        assert_eq!(values_of(&redacted, "effective_gid"), [gid.as_str()]);
        assert_eq!(values_of(&redacted, "pipewire.sec.gid"), [gid.as_str()]);
        assert_eq!(
            values_of(&redacted, "gid"),
            [placeholder(Kind::GroupId, "995")]
        );
        let user = redacted
            .records
            .iter()
            .find(|r| r.member == "instrument_user")
            .unwrap();
        let groups = user.field("groups").and_then(Native::as_list).unwrap();
        assert_eq!(groups.len(), 4);
        for group in groups {
            let group = group.as_str().unwrap_or_default();
            assert!(is_placeholder(group, Kind::GroupId), "{group}");
        }
        assert_eq!(groups[3].as_str(), Some(gid.as_str()));
        // 4, 27, 995 and the user's own.
        assert_eq!(count(&report, Kind::GroupId).distinct, 4);
    }

    #[test]
    fn a_value_is_never_replaced_inside_a_placeholder() {
        // A login that is the word a placeholder begins with, on a machine
        // whose name is another such word.
        let mut capture = holding(Native::Map(vec![
            text_field("user", "user"),
            text_field("application.process.user", "mail"),
            text_field("config.name", "/home/user/.config of user, who has mail"),
            text_field("module.author", "ada@example.org wrote to user"),
        ]));
        capture.host = Some("host".to_owned());
        let (redacted, report) = redact(&capture, Asked::default());
        let text = serde_json::to_string(&redacted).unwrap();
        assert!(!text.contains("<<") && !text.contains(">>"), "{text}");
        let (user, mail_login, home, mail) = (
            placeholder(Kind::LoginName, "user"),
            placeholder(Kind::LoginName, "mail"),
            placeholder(Kind::HomeDirectory, "/home/user"),
            placeholder(Kind::MailAddress, "ada@example.org"),
        );
        assert_eq!(
            values_of(&redacted, "config.name"),
            [format!("{home}/.config of {user}, who has {mail_login}")]
        );
        assert_eq!(
            values_of(&redacted, "module.author"),
            [format!("{mail} wrote to {user}")]
        );
        // A placeholder holds its stem, which is no place a value was left.
        assert_eq!(report.left_inside_longer_words, 0, "{text}");
    }

    #[test]
    fn what_was_left_inside_a_longer_word_is_said_last_and_plainly() {
        let (_, report, _) = bundle();
        assert_eq!(report.left_inside_longer_words, 1);
        let said = to_text(&report);
        let last = said.trim_end().lines().last().unwrap();
        assert!(
            last.starts_with("LOOK THESE OVER: 1 place(s) still hold a value")
                && last.contains("(host names 1)"),
            "{said}"
        );
    }

    #[test]
    fn what_is_kept_is_said_of_each_thing_a_reader_might_take_for_replaced() {
        let (_, report, _) = bundle();
        for said in [
            "the boot identifier",
            "process identifiers",
            "input devices as the kernel lists them",
            "the cookie of the PipeWire core",
            "the locale a program runs in",
            "which together give the time it was started",
            "byte values that are not text",
            "Percent-encoded, in hexadecimal or in base64",
            "a home directory that is not under /home or /Users",
            "the superuser, wherever it stands",
            "that read as a version",
        ] {
            assert!(
                report.kept.iter().any(|kept| kept.contains(said)),
                "nothing says: {said}"
            );
        }
        // And each of them is in the fixture's bundle as it was recorded.
        let (redacted, _, text) = bundle();
        assert_eq!(
            values_of(&redacted, "application.language"),
            ["sv_SE.UTF-8"]
        );
        assert_eq!(values_of(&redacted, "cookie"), ["2871340915"]);
        assert!(text.contains("Example Travel Keyboard"));
    }
}
