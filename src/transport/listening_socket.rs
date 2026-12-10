//! Which processes hold the listening Wayland socket, from `/proc/net/unix`.
//!
//! The holder of the server end of the instrument's connection
//! (`transport::connection_peer`) needs the kernel's socket diagnostics, and a
//! request for them would have the kernel load `unix_diag` where it is a
//! module that is not loaded, which is the common case (Debian builds it as
//! one). This lookup loads nothing: `/proc/net/unix` lists every Unix socket
//! of the reader's network namespace, and any user may read it.
//!
//! 1. The line of the listening socket bound to the display's path, the one
//!    `transport::wayland::socket_path` gives. Its inode is the listening
//!    socket's.
//! 2. Every process whose `/proc/<pid>/fd` holds a link to
//!    `socket:[<that inode>]`, by the search and the rule of
//!    `connection_peer` (`holders_of`, `choose`), with the process
//!    `SO_PEERCRED` names as the socket's creator. A wrapper that made the
//!    socket and handed it to the compositor, as `kwin_wayland_wrapper` does
//!    with `--wayland-fd`, may keep its own descriptor of it, and of the two
//!    the rule takes the child.
//!
//! The format is that of `unix_seq_show` in `net/unix/af_unix.c` of Linux
//! 6.12.58, read on 2026-12-04, with `__SO_ACCEPTCON` from
//! `include/linux/net.h` and `socket_state` from `include/uapi/linux/net.h` of
//! the same release. A header line, then one line for each socket:
//! `"%pK: %08X %08X %08X %04X %02X %5lu"`, which are the socket's address
//! (zeros or a hash to a reader without the right to see it), the reference
//! count, the protocol (always 0), the flags (`__SO_ACCEPTCON`, `1 << 16`,
//! where the socket is listening, and otherwise 0), the type, the state
//! (`SS_UNCONNECTED`, 1, for a socket with a file that is not connected,
//! which a listening one is) and the inode, padded on the left with spaces to
//! five places. A socket that is bound has a space and its name after that,
//! written byte for byte with nothing escaped, so a path may hold spaces; an
//! abstract name is written with an `@` in the place of each of its zero
//! bytes, the first one included. The line ends with a newline.
//!
//! The listening line is the one whose name is the path's bytes exactly,
//! whose flags include `__SO_ACCEPTCON` and whose state is `SS_UNCONNECTED`.
//! A name is compared as written and never resolved, so a compositor that
//! bound another spelling of the same path is not found. One such line gives
//! the inode. None, or more than one, gives none, and the lines are counted in
//! the record either way.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::Fault;
use super::connection_peer::{self, Held};

/// `__SO_ACCEPTCON`, `include/linux/net.h`: The socket is listening.
const SO_ACCEPTCON: u32 = 1 << 16;
/// `SS_UNCONNECTED`, `include/uapi/linux/net.h`.
const SS_UNCONNECTED: u8 = 1;

const PROC_NET_UNIX: &str = "/proc/net/unix";

/// One socket's line of `/proc/net/unix`, in the kernel's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnixLine<'a> {
    pub flags: u32,
    pub state: u8,
    pub inode: u64,
    /// The name as written, where the socket is bound.
    pub name: Option<&'a [u8]>,
}

impl UnixLine<'_> {
    fn is_listening(&self) -> bool {
        self.flags & SO_ACCEPTCON != 0 && self.state == SS_UNCONNECTED
    }
}

/// The next field of a line, after the spaces before it, and what follows it.
fn field(rest: &[u8]) -> Option<(&[u8], &[u8])> {
    let start = rest.iter().position(|byte| *byte != b' ')?;
    let rest = &rest[start..];
    let end = rest
        .iter()
        .position(|byte| *byte == b' ')
        .unwrap_or(rest.len());
    Some((&rest[..end], &rest[end..]))
}

fn hex<T: TryFrom<u32>>(text: &[u8], name: &str) -> Result<T, String> {
    std::str::from_utf8(text)
        .ok()
        .and_then(|text| u32::from_str_radix(text, 16).ok())
        .and_then(|value| T::try_from(value).ok())
        .ok_or_else(|| format!("the {name} column is not a hexadecimal number of its width"))
}

/// One line of the file, without its newline. The header and any line not
/// in the kernel's form are refused with why.
pub(crate) fn parse_line(line: &[u8]) -> Result<UnixLine<'_>, String> {
    let mut rest = line;
    let mut next = |name: &str| {
        let (value, after) = field(rest).ok_or_else(|| format!("the line has no {name} column"))?;
        rest = after;
        Ok::<_, String>(value)
    };
    let address = next("address")?;
    if address.last() != Some(&b':') {
        return Err(
            "the first column does not end with a colon, as a socket's address does".to_owned(),
        );
    }
    let _references = next("reference count")?;
    let _protocol = next("protocol")?;
    let flags = hex::<u32>(next("flags")?, "flags")?;
    let _type = hex::<u16>(next("type")?, "type")?;
    let state = hex::<u8>(next("state")?, "state")?;
    let inode = std::str::from_utf8(next("inode")?)
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .ok_or_else(|| "the inode column is not a decimal number".to_owned())?;
    let name = match rest {
        [] => None,
        [b' ', name @ ..] => Some(name),
        _ => return Err("the inode is followed by something other than one space".to_owned()),
    };
    Ok(UnixLine {
        flags,
        state,
        inode,
        name,
    })
}

/// What the lines of the file say of one path.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Lines {
    /// The socket lines, the header left out.
    pub read: u64,
    /// The lines not in the kernel's form, which name nothing.
    pub not_read: u64,
    /// The lines whose name is the path, in any state.
    pub with_path: u64,
    /// The inodes of the listening lines among them.
    pub listening: Vec<u64>,
}

impl Lines {
    /// The listening socket's inode: That of the one listening line, or why
    /// there is none.
    pub(crate) fn inode(&self, path: &str) -> Result<u64, String> {
        match self.listening.as_slice() {
            [inode] => Ok(*inode),
            [] => Err(format!(
                "/proc/net/unix has no listening socket bound to {path} ({} line(s) name the \
                 path, {} of {} line(s) were not in the kernel's form)",
                self.with_path, self.not_read, self.read
            )),
            more => Err(format!(
                "/proc/net/unix lists {} listening sockets bound to {path}, and one only is taken",
                more.len()
            )),
        }
    }
}

/// The lines of `/proc/net/unix` that name `path`, by the rule of the module.
pub(crate) fn lines_naming(text: &[u8], path: &[u8]) -> Lines {
    let mut lines = Lines::default();
    let mut all = text.split(|byte| *byte == b'\n');
    // The header is the first line, whatever it says.
    let _header = all.next();
    for line in all.filter(|line| !line.is_empty()) {
        lines.read += 1;
        let Ok(parsed) = parse_line(line) else {
            lines.not_read += 1;
            continue;
        };
        if parsed.name != Some(path) {
            continue;
        }
        lines.with_path += 1;
        if parsed.is_listening() {
            lines.listening.push(parsed.inode);
        }
    }
    lines
}

/// What the lookup found: The path, what the lines say of it, and the
/// holders of the listening socket where one line gave it, or why none did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listening {
    /// The path as text, for the record.
    pub path: String,
    pub lines: Lines,
    pub held: Result<Held, Fault>,
}

/// Look up the holders of the listening socket bound to `path`.
pub(crate) fn search(path: &Path) -> Result<Listening, Fault> {
    if !path.is_absolute() {
        return Err(Fault::not_available(format!(
            "the display's path {} is not absolute, and /proc/net/unix names a socket by the path \
             it was bound to",
            path.display()
        )));
    }
    let bytes = path.as_os_str().as_bytes();
    if bytes.contains(&b'\n') {
        return Err(Fault::not_available(format!(
            "the display's path {} holds a newline, which /proc/net/unix writes unescaped",
            path.display()
        )));
    }
    let text = std::fs::read(PROC_NET_UNIX).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            Fault::not_available(format!("{PROC_NET_UNIX} does not exist"))
        }
        std::io::ErrorKind::PermissionDenied => {
            Fault::refused(format!("{PROC_NET_UNIX} may not be read: {e}"))
        }
        _ => Fault::failed(format!("reading {PROC_NET_UNIX}: {e}")),
    })?;
    let shown = path.display().to_string();
    let lines = lines_naming(&text, bytes);
    let held = lines
        .inode(&shown)
        .map_err(Fault::not_available)
        .and_then(connection_peer::holders_of);
    Ok(Listening {
        path: shown,
        lines,
        held,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "Num       RefCount Protocol Flags    Type St Inode Path\n";

    #[test]
    fn a_line_is_read_in_the_kernels_columns_with_the_name_after_one_space() {
        let listening = parse_line(
            b"0000000000000000: 00000002 00000000 00010000 0001 01 41203 /run/user/1000/wayland-0",
        )
        .unwrap();
        assert_eq!(
            listening,
            UnixLine {
                flags: SO_ACCEPTCON,
                state: 1,
                inode: 41203,
                name: Some(b"/run/user/1000/wayland-0".as_slice()),
            }
        );
        assert!(listening.is_listening());

        // An accepted connection carries the listening socket's name, and is
        // connected and without the flag.
        let accepted = parse_line(
            b"0000000000000000: 00000003 00000000 00000000 0001 03 88002 /run/user/1000/wayland-0",
        )
        .unwrap();
        assert_eq!((accepted.state, accepted.inode), (3, 88002));
        assert!(!accepted.is_listening());

        // No name, and an inode of fewer than five places padded with spaces.
        let unnamed =
            parse_line(b"00000000a9777d4d: 00000003 00000000 00000000 0001 03   213").unwrap();
        assert_eq!((unnamed.inode, unnamed.name), (213, None));

        // An abstract name, written with @ for its zero bytes.
        let abstract_name = parse_line(
            b"000000009ddb8941: 00000002 00000000 00010000 0001 01 13603 @/tmp/.X11-unix/X0",
        )
        .unwrap();
        assert_eq!(abstract_name.name, Some(b"@/tmp/.X11-unix/X0".as_slice()));

        // A path with spaces, one of them leading, is written as it is.
        let spaced = parse_line(
            b"0000000000000000: 00000002 00000000 00010000 0001 01 70001  /run/my display/way land",
        )
        .unwrap();
        assert_eq!(spaced.name, Some(b" /run/my display/way land".as_slice()));

        // The header and lines not in the form are refused.
        assert!(parse_line(HEADER.trim_end().as_bytes()).is_err());
        assert!(parse_line(b"0000: 00000002 00000000 0001000Z 0001 01 5").is_err());
        assert!(parse_line(b"0000: 00000002 00000000 00010000 0001 01").is_err());
        assert!(parse_line(b"0000: 00000002 00000000 00010000 0001 01 12x").is_err());
        assert!(parse_line(b"0000: 00000002 00000000 00010000 0001 101 5").is_err());
    }

    fn file(lines: &[&str]) -> Vec<u8> {
        let mut text = HEADER.to_owned();
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        text.into_bytes()
    }

    const DISPLAY: &str = "/run/user/1000/wayland-0";

    #[test]
    fn the_one_listening_line_bound_to_the_path_gives_the_inode() {
        let text = file(&[
            "0000000000000000: 00000003 00000000 00000000 0001 03 88002 /run/user/1000/wayland-0",
            "0000000000000000: 00000002 00000000 00010000 0001 01 41203 /run/user/1000/wayland-0",
            "0000000000000000: 00000002 00000000 00010000 0001 01 41207 /run/user/1000/wayland-1",
            "0000000000000000: 00000002 00000000 00010000 0001 01 41209 @/run/user/1000/wayland-0",
            "0000000000000000: 00000003 00000000 00000000 0001 03 41210",
            "not a line of the kernel's",
        ]);
        let lines = lines_naming(&text, DISPLAY.as_bytes());
        assert_eq!(
            lines,
            Lines {
                read: 6,
                not_read: 1,
                with_path: 2,
                listening: vec![41203],
            }
        );
        assert_eq!(lines.inode(DISPLAY), Ok(41203));

        // A path that only begins with the display's names another socket.
        let longer = file(&[
            "0000000000000000: 00000002 00000000 00010000 0001 01 41203 /run/user/1000/wayland-0.lock",
        ]);
        assert_eq!(
            lines_naming(&longer, DISPLAY.as_bytes()).listening,
            Vec::<u64>::new()
        );
    }

    #[test]
    fn no_listening_line_or_more_than_one_gives_no_inode_and_says_how_many() {
        // Only connections name the path: The listener's line is gone, or it
        // is in another network namespace.
        let connected = file(&[
            "0000000000000000: 00000003 00000000 00000000 0001 03 88002 /run/user/1000/wayland-0",
        ]);
        let why = lines_naming(&connected, DISPLAY.as_bytes())
            .inode(DISPLAY)
            .unwrap_err();
        assert!(why.contains("no listening socket bound to"), "{why}");
        assert!(why.contains("1 line(s) name the path"), "{why}");

        // The flag without the state, as a listening socket whose file was
        // closed, is not listening.
        let closing = file(&[
            "0000000000000000: 00000002 00000000 00010000 0001 04 41203 /run/user/1000/wayland-0",
        ]);
        assert!(
            lines_naming(&closing, DISPLAY.as_bytes())
                .inode(DISPLAY)
                .is_err()
        );

        let two = file(&[
            "0000000000000000: 00000002 00000000 00010000 0001 01 41203 /run/user/1000/wayland-0",
            "0000000000000000: 00000002 00000000 00010000 0001 01 41301 /run/user/1000/wayland-0",
        ]);
        let lines = lines_naming(&two, DISPLAY.as_bytes());
        assert_eq!(lines.listening, vec![41203, 41301]);
        let why = lines.inode(DISPLAY).unwrap_err();
        assert!(why.contains("lists 2 listening sockets"), "{why}");
    }

    #[test]
    fn a_path_that_is_not_absolute_is_not_looked_up() {
        let fault = search(Path::new("wayland-0")).unwrap_err();
        assert!(fault.message.contains("not absolute"), "{fault}");
    }

    /// The parse against this machine's own file, and the whole lookup on a
    /// socket this process set listening under an abstract name: Its line is
    /// found by the name the kernel writes, and this process holds it.
    #[test]
    fn this_machines_file_is_read_and_a_listening_socket_of_this_process_is_found() {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::{SocketAddr, UnixListener};

        let name = format!("lamco-dsi-tools-listening-test-{}", std::process::id());
        let listener =
            UnixListener::bind_addr(&SocketAddr::from_abstract_name(name.as_bytes()).unwrap())
                .unwrap();
        let text = std::fs::read(PROC_NET_UNIX).unwrap();
        let written = format!("@{name}");
        let lines = lines_naming(&text, written.as_bytes());
        assert_eq!(
            lines.not_read, 0,
            "every line of this machine's file is read"
        );
        assert!(lines.read > 0);
        let inode = lines.inode(&written).unwrap();
        let held = connection_peer::holders_of(inode).unwrap();
        let own = i32::try_from(std::process::id()).unwrap();
        assert!(held.holders.iter().any(|h| h.pid == own), "{held:?}");
        drop(listener);
    }
}
