//! Addresses told by their shape: A MAC address, an IPv4 address, an IPv6
//! address and a mail address, wherever one stands in a text.
//!
//! The redaction replaces what this finds. No field says "this is an
//! address", so the shape is all there is to go by, and each rule below is
//! written to take what is an address and to leave what only looks like
//! one. Where a rule cannot tell, it takes the text: A version number
//! replaced by mistake costs a reader one figure, and an address left in
//! costs the person who published it.
//!
//! The rules, each stated where it is implemented:
//!
//! - A MAC address is six groups of two hexadecimal digits with one
//!   separator throughout, a colon, a hyphen or an underscore
//!   ([`mac_at`]).
//! - An IPv4 address is four decimal numbers of 0 to 255 with dots between
//!   them, unless it reads as a version ([`ipv4_at`], [`reads_as_version`]).
//! - An IPv6 address is eight groups of hexadecimal digits with colons
//!   between them, or fewer with one `::` ([`ipv6_at`]).
//! - A mail address is a local part, an `@` and a domain whose last label
//!   is alphabetic ([`mail_around`]).
//!
//! Left as they are, since they name no machine: The all-zero and the
//! broadcast MAC address, the IPv4 addresses `0.0.0.0`, `127.x.x.x` and
//! every one that begins with 255 (a netmask or the broadcast address), and
//! the IPv6 addresses `::` and `::1`.

/// A kind of address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Mac,
    Ipv4,
    Ipv6,
    Mail,
}

/// An address found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub shape: Shape,
    /// Where it stands, as byte offsets into the text.
    pub start: usize,
    pub end: usize,
    /// The address in one spelling, so that two spellings of one address
    /// are one value: Lower case, and a MAC address with colons.
    pub canonical: String,
}

/// Every address in a text, in order, none overlapping another.
///
/// `version_context` says that the text is the value of a field named as a
/// version, in which four numbers with dots are never an IPv4 address.
pub(crate) fn find_in(text: &str, version_context: bool) -> Vec<Found> {
    let bytes = text.as_bytes();
    let mut found: Vec<Found> = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'@')
        .filter_map(|(at, _)| mail_around(bytes, at))
        .collect();
    let mails: Vec<(usize, usize)> = found.iter().map(|mail| (mail.start, mail.end)).collect();
    let mut at = 0;
    while at < bytes.len() {
        if let Some((_, end)) = mails
            .iter()
            .find(|(start, end)| (*start..*end).contains(&at))
        {
            at = *end;
            continue;
        }
        let here = mac_at(bytes, at)
            .or_else(|| ipv6_at(bytes, at))
            .or_else(|| ipv4_at(bytes, at, version_context));
        match here {
            Some(Candidate { end, address }) => {
                found.extend(address.map(|(shape, canonical)| Found {
                    shape,
                    start: at,
                    end,
                    canonical,
                }));
                at = end;
            }
            None => at += 1,
        }
    }
    found.sort_by_key(|one| one.start);
    found
}

/// Text of an address's shape. `address` is absent for one that is left as
/// it is because it names no machine; the scan still steps over it.
struct Candidate {
    end: usize,
    address: Option<(Shape, String)>,
}

fn alphanumeric(byte: Option<&u8>) -> bool {
    byte.is_some_and(u8::is_ascii_alphanumeric)
}

fn hex(byte: Option<&u8>) -> bool {
    byte.is_some_and(u8::is_ascii_hexdigit)
}

fn before(bytes: &[u8], at: usize) -> Option<&u8> {
    at.checked_sub(1).and_then(|index| bytes.get(index))
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_ascii_lowercase()
}

/// A MAC address that starts at `at`.
///
/// Six groups of exactly two hexadecimal digits, with the same separator
/// between each: A colon as the kernel writes one, a hyphen, or an
/// underscore as `BlueZ` and `PipeWire` write one in an object's name
/// (`dev_AA_BB_CC_DD_EE_FF`). It is not taken when it is part of a longer
/// run of such groups, which is a dump of bytes and no address, or when a
/// letter or a digit stands right against it. With a hyphen or an
/// underscore it has to hold a letter, since six pairs of decimal digits
/// set off that way are as likely a date and a time.
fn mac_at(bytes: &[u8], at: usize) -> Option<Candidate> {
    const GROUPS: usize = 6;
    const LENGTH: usize = GROUPS * 3 - 1;
    let run = bytes.get(at..at + LENGTH)?;
    let separator = run[2];
    if !matches!(separator, b':' | b'-' | b'_') || alphanumeric(before(bytes, at)) {
        return None;
    }
    let shaped = run.chunks(3).all(|group| {
        hex(group.first()) && hex(group.get(1)) && group.get(2).is_none_or(|s| *s == separator)
    });
    let end = at + LENGTH;
    let goes_on = bytes.get(end) == Some(&separator) && hex(bytes.get(end + 1));
    let went_before = before(bytes, at) == Some(&separator)
        && at >= 3
        && hex(bytes.get(at - 3))
        && hex(bytes.get(at - 2));
    if !shaped || goes_on || went_before || alphanumeric(bytes.get(end)) {
        return None;
    }
    let digits: Vec<u8> = run
        .iter()
        .filter(|byte| byte.is_ascii_hexdigit())
        .map(u8::to_ascii_lowercase)
        .collect();
    if separator != b':' && digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let names_no_device =
        digits.iter().all(|digit| *digit == b'0') || digits.iter().all(|digit| *digit == b'f');
    let canonical = digits
        .chunks(2)
        .map(text_of)
        .collect::<Vec<String>>()
        .join(":");
    Some(Candidate {
        end,
        address: (!names_no_device).then_some((Shape::Mac, canonical)),
    })
}

/// The words that say the number after them is a version.
const VERSION_WORDS: [&str; 5] = ["ver", "v", "release", "rev", "revision"];

/// Whether four numbers with dots, from `at` to `end`, read as a version.
///
/// They do when the word before them says so (`version 1.4.2.1`,
/// `"driver_version": "1.4.2.1"`, where the word ends in `version` or is
/// one of [`VERSION_WORDS`]), when they are joined to a name by a hyphen or
/// an underscore (`libexample-1.4.2.1`), and when a `+` or a `~` joins a
/// suffix to them as a distribution's package version has it
/// (`1.4.2.1+b1`). A version that stands after a bare name and a space
/// (`Example 1.4.2.1`) reads as an address and is taken as one.
fn reads_as_version(bytes: &[u8], at: usize, end: usize) -> bool {
    let joined_to_a_name = matches!(before(bytes, at), Some(b'-' | b'_'))
        && at >= 2
        && alphanumeric(bytes.get(at - 2));
    let suffixed = matches!(bytes.get(end), Some(b'+' | b'~')) && alphanumeric(bytes.get(end + 1));
    let mut word_end = at;
    while before(bytes, word_end).is_some_and(|byte| b" \t=:\"'(".contains(byte)) {
        word_end -= 1;
    }
    let mut word_start = word_end;
    while before(bytes, word_start)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        word_start -= 1;
    }
    let word = text_of(&bytes[word_start..word_end]);
    joined_to_a_name
        || suffixed
        || word.ends_with("version")
        || VERSION_WORDS.contains(&word.as_str())
}

/// An IPv4 address that starts at `at`.
///
/// Four decimal numbers of 0 to 255, none written with a leading zero, with
/// dots between them. It is not taken when a letter, a digit, a dot or an
/// underscore stands right before it or a letter, a digit or a dot and a
/// digit right after it, which is a longer number (an object identifier, a
/// library's file name), nor when it reads as a version.
fn ipv4_at(bytes: &[u8], at: usize, version_context: bool) -> Option<Candidate> {
    if !bytes.get(at)?.is_ascii_digit()
        || alphanumeric(before(bytes, at))
        || matches!(before(bytes, at), Some(b'.' | b'_'))
    {
        return None;
    }
    let mut end = at;
    let mut numbers = [0_u16; 4];
    for (index, number) in numbers.iter_mut().enumerate() {
        if index > 0 {
            if bytes.get(end) != Some(&b'.') {
                return None;
            }
            end += 1;
        }
        let digits = bytes[end..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let written = std::str::from_utf8(&bytes[end..end + digits]).ok()?;
        if digits == 0 || digits > 3 || (digits > 1 && written.starts_with('0')) {
            return None;
        }
        *number = written.parse().ok().filter(|value| *value <= 255)?;
        end += digits;
    }
    let goes_on = alphanumeric(bytes.get(end))
        || (bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit));
    if goes_on {
        return None;
    }
    let names_no_machine = numbers == [0; 4] || numbers[0] == 127 || numbers[0] == 255;
    let kept = names_no_machine || version_context || reads_as_version(bytes, at, end);
    Some(Candidate {
        end,
        address: (!kept).then(|| (Shape::Ipv4, text_of(&bytes[at..end]))),
    })
}

/// An IPv6 address that starts at `at`.
///
/// Groups of one to four hexadecimal digits with colons between them:
/// Eight of them, or fewer with one `::` among them. It has to hold a
/// decimal digit, which nearly every address does and which the `a::b` of
/// a program's own names seldom does, and no letter, digit, colon or dot
/// may stand right against it. A clock value (`10:31:05`) has too few
/// groups and no `::`, a PCI address (`0000:00:1f.3`) likewise, and a MAC
/// address has six. Eight groups of two digits are taken, whatever they
/// were meant as. An address is taken in the spelling it stands in: Two
/// spellings of one address are two values.
fn ipv6_at(bytes: &[u8], at: usize) -> Option<Candidate> {
    let starts = hex(bytes.get(at)) || bytes.get(at..at + 2) == Some(b"::");
    if !starts || alphanumeric(before(bytes, at)) || matches!(before(bytes, at), Some(b':' | b'.'))
    {
        return None;
    }
    let mut end = at
        + bytes[at..]
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit() || **byte == b':')
            .count();
    let run_end = end;
    // A colon that ends the run and is no part of a `::` belongs to what
    // follows, as in `fe80::1: unreachable`.
    if bytes[at..end].ends_with(b":") && !bytes[at..end].ends_with(b"::") {
        end -= 1;
    }
    let goes_on = alphanumeric(bytes.get(run_end))
        || (bytes.get(run_end) == Some(&b'.') && hex(bytes.get(run_end + 1)));
    let written = std::str::from_utf8(&bytes[at..end]).ok()?;
    let compressed = written.matches("::").count();
    let groups: Vec<&str> = written
        .split(':')
        .filter(|group| !group.is_empty())
        .collect();
    let well_formed = !written.contains(":::")
        && groups.iter().all(|group| group.len() <= 4)
        && match compressed {
            0 => groups.len() == 8 && !written.starts_with(':') && !written.ends_with(':'),
            1 => (1..=7).contains(&groups.len()),
            _ => false,
        };
    if goes_on || !well_formed || !written.bytes().any(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value: u128 = groups
        .iter()
        .filter_map(|group| u128::from_str_radix(group, 16).ok())
        .sum();
    let names_no_machine = value == 0 || written == "::1";
    Some(Candidate {
        end,
        address: (!names_no_machine).then(|| (Shape::Ipv6, written.to_ascii_lowercase())),
    })
}

/// What a systemd unit's name ends in. `user@1001.service` has the shape of
/// a mail address and is none.
const UNIT_SUFFIXES: [&str; 11] = [
    "service",
    "socket",
    "slice",
    "scope",
    "target",
    "mount",
    "automount",
    "timer",
    "path",
    "device",
    "swap",
];

/// The mail address around the `@` at `at`.
///
/// The local part is letters, digits and `. _ % + -`; the domain is labels
/// of letters, digits and hyphens with dots between them, at least two, the
/// last of two or more letters. A systemd unit's name is left
/// ([`UNIT_SUFFIXES`]). Whose address it is makes no difference: The
/// address of a program's author in a property the program set is taken
/// like any other, since nothing in the text says which is which.
fn mail_around(bytes: &[u8], at: usize) -> Option<Found> {
    let local = |byte: &u8| byte.is_ascii_alphanumeric() || b"._%+-".contains(byte);
    let domain = |byte: &u8| byte.is_ascii_alphanumeric() || b".-".contains(byte);
    let mut start = at - bytes[..at].iter().rev().take_while(|b| local(b)).count();
    while start < at && bytes[start] == b'.' {
        start += 1;
    }
    let mut end = at + 1 + bytes[at + 1..].iter().take_while(|b| domain(b)).count();
    while end > at + 1 && b".-".contains(&bytes[end - 1]) {
        end -= 1;
    }
    let host = text_of(&bytes[at + 1..end]);
    let labels: Vec<&str> = host.split('.').collect();
    let last = labels.last()?;
    let shaped = start < at
        && labels.len() >= 2
        && labels.iter().all(|label| !label.is_empty())
        && last.len() >= 2
        && last.bytes().all(|byte| byte.is_ascii_alphabetic())
        && !UNIT_SUFFIXES.contains(last);
    shaped.then(|| Found {
        shape: Shape::Mail,
        start,
        end,
        canonical: text_of(&bytes[start..end]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(Shape, String)> {
        find_in(text, false)
            .into_iter()
            .map(|one| (one.shape, one.canonical))
            .collect()
    }

    fn nothing_in(texts: &[&str]) {
        for text in texts {
            assert_eq!(found(text), [], "{text}");
        }
    }

    #[test]
    fn a_mac_address_is_found_with_each_separator_and_in_either_case() {
        let mac = (Shape::Mac, "a4:5e:60:c1:9b:02".to_owned());
        for text in [
            "a4:5e:60:c1:9b:02",
            "phys A4:5E:60:C1:9B:02 (bluetooth)",
            "bluez_output.A4_5E_60_C1_9B_02.1",
            "/org/bluez/hci0/dev_A4_5E_60_C1_9B_02",
            "a4-5e-60-c1-9b-02",
        ] {
            assert_eq!(found(text), std::slice::from_ref(&mac), "{text}");
        }
    }

    #[test]
    fn what_only_looks_like_a_mac_address_is_left() {
        nothing_in(&[
            // A dump of bytes, longer than an address.
            "00:ff:ff:ff:ff:ff:ff:00:1e:6d:a4:5e",
            // A clock value, and a date and time set off with hyphens.
            "10:31:05",
            "20-26-11-28-10-31",
            // The addresses that name no device.
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
            // A PCI address and the kernel's name for a USB port.
            "0000:00:1f.3",
            "usb-0000:00:14.0-1/input0",
            // Part of a longer word.
            "xa4:5e:60:c1:9b:02",
            "a4:5e:60:c1:9b:02z",
        ]);
    }

    #[test]
    fn an_ipv4_address_is_found_and_a_version_is_not() {
        let address = |text: &str| vec![(Shape::Ipv4, text.to_owned())];
        assert_eq!(found("192.0.2.20"), address("192.0.2.20"));
        assert_eq!(found("tcp:198.51.100.5:4713"), address("198.51.100.5"));
        assert_eq!(found("from 172.16.0.9, port 22"), address("172.16.0.9"));
        assert_eq!(found("[::ffff:198.51.100.5]"), address("198.51.100.5"));
        nothing_in(&[
            "version 1.4.2.1",
            "Version: 1.4.2.1",
            "\"driver_version\": \"1.4.2.1\"",
            "v1.4.2.1",
            "libexample-1.4.2.1",
            "libexample.so.1.4.2.1",
            "example_1.4.2.1",
            "1.4.2.1+b1",
            "1.4.2.1~rc1",
            // More numbers than an address has, and fewer.
            "1.3.6.1.4.1",
            "6.12.118",
            "1.10.1",
            // Numbers no address holds.
            "120.0.6099.129",
            "01.02.03.04",
            // Addresses that name no machine.
            "127.0.0.1",
            "0.0.0.0",
            "255.255.255.0",
        ]);
        // The field's own name says what its value is.
        assert_eq!(find_in("1.4.2.1", true), []);
        // After a bare name the same text is taken, which is the safe side.
        assert_eq!(found("Example 1.4.2.1"), address("1.4.2.1"));
    }

    #[test]
    fn an_ipv6_address_is_found_whole_or_compressed() {
        let address = |text: &str| vec![(Shape::Ipv6, text.to_owned())];
        assert_eq!(
            found("fe80::a65e:60ff:fec1:9b02"),
            address("fe80::a65e:60ff:fec1:9b02")
        );
        assert_eq!(found("[2001:DB8::7]:4713"), address("2001:db8::7"));
        assert_eq!(
            found("2001:db8:0:0:0:0:2:1"),
            address("2001:db8:0:0:0:0:2:1")
        );
        assert_eq!(found("fd00::5: unreachable"), address("fd00::5"));
        assert_eq!(found("fe80::1%eth0"), address("fe80::1"));
    }

    #[test]
    fn what_only_looks_like_an_ipv6_address_is_left() {
        nothing_in(&[
            // Clock values and a time with a fraction.
            "10:31:05",
            "2026-11-19T10:31:05.512004117+00:00",
            "00:00:10",
            // A PCI address, and the kernel's name for a USB interface.
            "0000:00:1f.3",
            "usb-0000:00:14.0-1.2:1.0",
            // A bus unique name.
            ":1.42",
            // Names of a program's own.
            "std::fd",
            "PipeWire:Interface:Node",
            "bad::face",
            "alsa:pcm:0:front:0:playback",
            // Hexadecimal identifiers.
            "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
            "5b0c9a52-7d1e-4f6a-9c3b-2e8d4a6f1b70",
            // The addresses that name no machine.
            "::1",
            "::",
            "0:0:0:0:0:0:0:0",
            // Nine groups are no address.
            "1:2:3:4:5:6:7:8:9",
        ]);
    }

    #[test]
    fn a_mail_address_is_found_and_a_unit_name_is_not() {
        assert_eq!(
            found("Ada Example <Ada.Example@mail.example.org>"),
            [(Shape::Mail, "ada.example@mail.example.org".to_owned())]
        );
        assert_eq!(
            found("mailto:ada+lists@example.org."),
            [(Shape::Mail, "ada+lists@example.org".to_owned())]
        );
        nothing_in(&[
            "user@1001.service",
            "getty@tty1.service",
            "user-runtime-dir@1001.service",
            "wl_output@12",
            "tester@example-cosmic: ~",
            "@example.org",
            "ada@example",
            "ada@example.o1",
        ]);
    }

    #[test]
    fn several_addresses_in_one_text_are_found_in_order() {
        let all = find_in(
            "ada@example.org from 198.51.100.5 (a4:5e:60:c1:9b:02) via fe80::7",
            false,
        );
        let shapes: Vec<Shape> = all.iter().map(|one| one.shape).collect();
        assert_eq!(shapes, [Shape::Mail, Shape::Ipv4, Shape::Mac, Shape::Ipv6]);
        assert!(all.windows(2).all(|pair| pair[0].end <= pair[1].start));
    }
}
