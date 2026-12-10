//! Which process holds the server end of the instrument's own Wayland
//! connection.
//!
//! `SO_PEERCRED` on a connected Unix socket gives the credentials the
//! listening socket had when `listen` was called: The process that made the
//! display socket. Where a wrapper makes the socket and hands it to the
//! compositor, as `kwin_wayland_wrapper` does for `kwin_wayland` with
//! `--wayland-fd`, that is the wrapper, which spends next to no processor
//! time. The compositor is the process that accepted the connection and
//! answers on it, and the kernel can say which socket that is:
//!
//! 1. The inode of the instrument's end, from `fstat` on its descriptor.
//! 2. The inode of the other end, from the kernel's socket diagnostics: One
//!    `SOCK_DIAG_BY_FAMILY` request on a `NETLINK_SOCK_DIAG` socket, with a
//!    `unix_diag_req` that names the inode and asks for `UDIAG_SHOW_PEER`,
//!    answered by one `unix_diag_msg` whose `UNIX_DIAG_PEER` attribute is the
//!    peer's inode.
//! 3. Every process whose `/proc/<pid>/fd` holds a link to
//!    `socket:[<that inode>]`. A process whose descriptors may not be read,
//!    which is one of another user, is skipped and counted.
//!
//! The layouts are those of `linux/netlink.h`, `linux/sock_diag.h` and
//! `linux/unix_diag.h` as Debian's `linux-libc-dev` 6.12.118 installs them,
//! read on 2026-12-04, with the kernel's side read in `net/unix/diag.c` and
//! `net/core/sock_diag.c` of Linux 6.12.58 the same day. Every number is in
//! the host's byte order. The request is a 16 byte `nlmsghdr` (`nlmsg_len`,
//! `nlmsg_type` 20, `nlmsg_flags` `NLM_F_REQUEST`, `nlmsg_seq`, `nlmsg_pid`
//! 0) and a 24 byte `unix_diag_req` (`sdiag_family` `AF_UNIX`,
//! `sdiag_protocol` 0, two bytes of padding, `udiag_states` every state,
//! `udiag_ino`, `udiag_show` `UDIAG_SHOW_PEER`, and `udiag_cookie` both words
//! `INET_DIAG_NOCOOKIE`, which has the kernel skip its check of the cookie).
//! Without `NLM_F_DUMP` the kernel looks the one socket up
//! (`unix_diag_get_exact`). The answer is a header and a 16 byte
//! `unix_diag_msg` followed by attributes (`nlattr`: A 16-bit length that
//! counts its own four bytes, a 16-bit type, the value, padding to four
//! bytes), or an `NLMSG_ERROR` with the negative error number. `UNIX_DIAG_PEER`
//! is attribute 2 and holds a 32-bit inode. A socket with no peer has no such
//! attribute, and a peer that has no file yet, which is a connection the
//! server has not accepted, gives 0.
//!
//! The kernel loads the module that answers for `AF_UNIX`, `unix_diag`, when a
//! request for that family comes and the module is not loaded
//! (`__sock_diag_cmd` calls `sock_load_diag_module`, with no check of the
//! caller's rights). Nothing here loads a kernel module, so the request is
//! sent only where `unix_diag` is already in the kernel: Listed in
//! `/proc/modules`, listed in `modules.builtin` of the running release, or on
//! a kernel with no loadable modules at all. Anywhere else the lookup is not
//! made, and the reason says so. `NETLINK_SOCK_DIAG` itself is part of the
//! kernel's core and loads nothing.
//!
//! Which holder is taken, decided by [`choose`]:
//!
//! - One process holds the server end: It is taken, whether or not it is the
//!   process `SO_PEERCRED` names.
//! - Two hold it, one of them the process `SO_PEERCRED` names, and the other's
//!   parent (field 4 of its `/proc/<pid>/stat`) is that process: The other is
//!   taken. A process that made the socket, started a child and handed the
//!   connection to it is the case this covers, and the child is the one that
//!   answers.
//! - Any other set, none included, takes no process. Every holder is recorded
//!   either way, and the caller falls back to the holder of the listening
//!   socket (`transport::listening_socket`), which the same search and the
//!   same rule find without the socket diagnostics, and then to the process
//!   `SO_PEERCRED` names, and says why.

use std::io::ErrorKind;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use rustix::net::netlink::{self, SocketAddrNetlink};
use rustix::net::{AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType};

use super::listening_socket::Listening;
use super::{Fault, FaultKind, host};

/// `SOCK_DIAG_BY_FAMILY`, `linux/sock_diag.h`.
const SOCK_DIAG_BY_FAMILY: u16 = 20;
/// `NLMSG_ERROR`, `linux/netlink.h`.
const NLMSG_ERROR: u16 = 2;
/// `NLM_F_REQUEST`, `linux/netlink.h`. The kernel acts on no message without
/// it.
const NLM_F_REQUEST: u16 = 1;
/// `AF_UNIX`, `linux/socket.h`.
const AF_UNIX: u8 = 1;
/// `UDIAG_SHOW_PEER`, `linux/unix_diag.h`.
const UDIAG_SHOW_PEER: u32 = 4;
/// `UNIX_DIAG_PEER`, `linux/unix_diag.h`: The third of an enum that starts at
/// `UNIX_DIAG_NAME`, 0.
const UNIX_DIAG_PEER: u16 = 2;
/// `INET_DIAG_NOCOOKIE`, `linux/inet_diag.h`.
const NO_COOKIE: u32 = u32::MAX;
/// `NLA_TYPE_MASK`, `linux/netlink.h`: The type without the two flag bits.
const NLA_TYPE_MASK: u16 = 0x3fff;

const HEADER_LEN: usize = 16;
const REQUEST_BYTES: u32 = 40;
const UNIX_DIAG_MSG_LEN: usize = 16;
/// A header and a `unix_diag_req`.
pub(crate) const REQUEST_LEN: usize = REQUEST_BYTES as usize;
/// The kernel's answer is a header, a `unix_diag_msg` and one attribute of
/// eight bytes. This leaves room for more, and an answer longer still is
/// refused as cut off.
const ANSWER_ROOM: usize = 1024;
/// The kernel answers inside the `sendto` call, so this is a bound on
/// something that does not happen and never a wait in practice.
const ANSWER_WAIT: Duration = Duration::from_secs(1);
/// The number the instrument gives its one request.
const SEQUENCE: u32 = 1;

/// The process `SO_PEERCRED` names for the instrument's connection, which is
/// the one that made the display socket.
#[derive(Debug, Clone)]
pub(crate) struct Creator {
    pub pid: i32,
    pub uid: u32,
    /// `/proc/<pid>/comm`, read when it was named.
    pub comm: Result<String, Fault>,
}

/// One process that holds the server end of the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Holder {
    pub pid: i32,
    /// Its parent, from field 4 of its stat file, or why that was not read.
    pub ppid: Result<i32, String>,
    pub comm: Result<String, String>,
}

/// The processes that hold one socket, as the search of `/proc/<pid>/fd`
/// found them. The listening socket's lookup
/// (`transport::listening_socket`) makes the same search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    /// The socket's inode.
    pub inode: u64,
    pub holders: Vec<Holder>,
    /// The process directories under `/proc` that were looked in.
    pub processes_searched: u64,
    /// Those of them whose descriptors could not be read.
    pub processes_not_readable: u64,
}

/// What the search for the connection's server end found: The inode of the
/// instrument's end, and the holders of the other end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Search {
    pub client_inode: u64,
    pub peer: Held,
}

/// The instrument's connection as the kernel describes it: Who made the
/// socket, who holds the other end, and who holds the listening socket, each
/// with why it was not read.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub creator: Result<Creator, Fault>,
    pub peer: Result<Search, Fault>,
    /// The holders of the listening socket (`transport::listening_socket`),
    /// which decide where the holders of the other end do not. The lookup is
    /// made and recorded either way.
    pub listening: Result<Listening, Fault>,
}

/// Which holder is taken, by the rule of the module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    Taken { pid: i32, because: String },
    NoneTaken(String),
}

/// The holder the rule of the module takes, or why none is. `creator` is
/// the process `SO_PEERCRED` named, where it was read. The rule is the same
/// for the server end of a connection and for the listening socket.
pub(crate) fn choose(held: &Held, creator: Option<i32>) -> Choice {
    let peer = held.inode;
    match held.holders.as_slice() {
        [] => Choice::NoneTaken(format!(
            "no process whose descriptors could be read holds socket:[{peer}], and {} of {} \
             processes could not be read",
            held.processes_not_readable, held.processes_searched
        )),
        [only] => Choice::Taken {
            pid: only.pid,
            because: format!("the one process that holds socket:[{peer}]"),
        },
        [first, second] => {
            let Some(creator) = creator else {
                return Choice::NoneTaken(format!(
                    "two processes hold socket:[{peer}] and SO_PEERCRED named no process to tell \
                     them apart by"
                ));
            };
            let other = match (first.pid == creator, second.pid == creator) {
                (true, false) => second,
                (false, true) => first,
                _ => {
                    return Choice::NoneTaken(format!(
                        "two processes hold socket:[{peer}] and neither is the process SO_PEERCRED \
                         named ({creator})"
                    ));
                }
            };
            match &other.ppid {
                Ok(parent) if *parent == creator => Choice::Taken {
                    pid: other.pid,
                    because: format!(
                        "socket:[{peer}] is held by the process SO_PEERCRED named ({creator}) and \
                         by a child of it, and the child is taken"
                    ),
                },
                Ok(parent) => Choice::NoneTaken(format!(
                    "socket:[{peer}] is held by the process SO_PEERCRED named ({creator}) and by \
                     process {}, whose parent is {parent} and not that process",
                    other.pid
                )),
                Err(why) => Choice::NoneTaken(format!(
                    "socket:[{peer}] is held by the process SO_PEERCRED named ({creator}) and by \
                     process {}, whose parent was not read: {why}",
                    other.pid
                )),
            }
        }
        more => Choice::NoneTaken(format!(
            "{} processes hold socket:[{peer}], and the rule takes one only of two",
            more.len()
        )),
    }
}

/// The request for the peer of the socket with inode `inode`.
pub(crate) fn diag_request(inode: u32, sequence: u32) -> [u8; REQUEST_LEN] {
    let mut out = [0u8; REQUEST_LEN];
    out[0..4].copy_from_slice(&REQUEST_BYTES.to_ne_bytes());
    out[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    out[6..8].copy_from_slice(&NLM_F_REQUEST.to_ne_bytes());
    out[8..12].copy_from_slice(&sequence.to_ne_bytes());
    // nlmsg_pid 0 is the kernel, and the bytes are zero already, as are
    // sdiag_protocol and the padding.
    out[16] = AF_UNIX;
    out[20..24].copy_from_slice(&u32::MAX.to_ne_bytes());
    out[24..28].copy_from_slice(&inode.to_ne_bytes());
    out[28..32].copy_from_slice(&UDIAG_SHOW_PEER.to_ne_bytes());
    out[32..36].copy_from_slice(&NO_COOKIE.to_ne_bytes());
    out[36..40].copy_from_slice(&NO_COOKIE.to_ne_bytes());
    out
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The peer's inode in the kernel's answer to [`diag_request`], or why the
/// answer gives none. `received` is the length the kernel said the answer
/// had, which is more than `answer` holds when it was cut off.
pub(crate) fn peer_inode_in(
    answer: &[u8],
    received: usize,
    inode: u32,
    sequence: u32,
) -> Result<u32, String> {
    if received > answer.len() {
        return Err(format!(
            "the answer was {received} bytes and only {} were read",
            answer.len()
        ));
    }
    let (Some(length), Some(kind), Some(answered)) =
        (u32_at(answer, 0), u16_at(answer, 4), u32_at(answer, 8))
    else {
        return Err(format!(
            "the answer of {} bytes is shorter than a netlink header",
            answer.len()
        ));
    };
    let length = length as usize;
    if length < HEADER_LEN || length > answer.len() {
        return Err(format!(
            "the answer's header gives a length of {length} bytes, and {} were read",
            answer.len()
        ));
    }
    if answered != sequence {
        return Err(format!(
            "the answer is to request {answered}, and the request was {sequence}"
        ));
    }
    let body = &answer[HEADER_LEN..length];
    if kind == NLMSG_ERROR {
        return Err(match u32_at(body, 0) {
            Some(code) => {
                let errno = code.cast_signed().wrapping_neg();
                format!(
                    "the kernel answered with error {errno} ({})",
                    rustix::io::Errno::from_raw_os_error(errno)
                )
            }
            None => {
                "the kernel answered with an error message too short to hold its number".to_owned()
            }
        });
    }
    if kind != SOCK_DIAG_BY_FAMILY {
        return Err(format!(
            "the answer is a message of type {kind}, and neither {SOCK_DIAG_BY_FAMILY} nor \
             {NLMSG_ERROR}"
        ));
    }
    if body.len() < UNIX_DIAG_MSG_LEN {
        return Err(format!(
            "the answer holds {} bytes after its header, fewer than a unix_diag_msg",
            body.len()
        ));
    }
    if body[0] != AF_UNIX {
        return Err(format!(
            "the answer is of address family {}, not AF_UNIX",
            body[0]
        ));
    }
    let described = u32_at(body, 4).unwrap_or_default();
    if described != inode {
        return Err(format!(
            "the answer describes socket {described}, and the request was of {inode}"
        ));
    }
    let peer = peer_attribute(&body[UNIX_DIAG_MSG_LEN..])?;
    if peer == 0 {
        return Err(
            "the kernel gave 0 as the peer's inode, which is a connection the compositor had not \
             accepted"
                .to_owned(),
        );
    }
    Ok(peer)
}

/// `UNIX_DIAG_PEER` among the attributes of an answer.
fn peer_attribute(mut attributes: &[u8]) -> Result<u32, String> {
    while !attributes.is_empty() {
        let (Some(length), Some(kind)) = (u16_at(attributes, 0), u16_at(attributes, 2)) else {
            return Err(format!(
                "an attribute is cut off after {} bytes",
                attributes.len()
            ));
        };
        let length = usize::from(length);
        if length < 4 || length > attributes.len() {
            return Err(format!(
                "an attribute gives a length of {length} bytes, and {} are left",
                attributes.len()
            ));
        }
        if kind & NLA_TYPE_MASK == UNIX_DIAG_PEER {
            return match (length, u32_at(attributes, 4)) {
                (8, Some(peer)) => Ok(peer),
                _ => Err(format!("UNIX_DIAG_PEER is {length} bytes long, not 8")),
            };
        }
        let padded = length.next_multiple_of(4).min(attributes.len());
        attributes = &attributes[padded..];
    }
    Err("the answer holds no UNIX_DIAG_PEER, so the kernel names no peer for the socket".to_owned())
}

/// Whether a request for `AF_UNIX` would be answered by a module already in
/// the kernel, and how that is known, or why the request is not sent.
/// `modules` is `/proc/modules` and `builtin` the running release's
/// `modules.builtin`.
pub(crate) fn unix_diag_in_kernel(
    modules: &Result<String, Fault>,
    builtin: &Result<String, Fault>,
) -> Result<&'static str, String> {
    match modules {
        Ok(text)
            if text
                .lines()
                .any(|line| line.split(' ').next() == Some("unix_diag")) =>
        {
            return Ok("unix_diag is listed in /proc/modules");
        }
        Err(fault) if fault.kind == FaultKind::NotAvailable => {
            return Ok("the kernel has no /proc/modules, so it loads no module");
        }
        _ => {}
    }
    if let Ok(text) = builtin
        && text
            .lines()
            .any(|line| line.trim_end().ends_with("/unix_diag.ko"))
    {
        return Ok("unix_diag is listed in modules.builtin");
    }
    let modules_said = match modules {
        Ok(_) => "is not in /proc/modules".to_owned(),
        Err(fault) => format!(
            "could not be looked for in /proc/modules ({})",
            fault.message
        ),
    };
    let builtin_said = match builtin {
        Ok(_) => "nor in modules.builtin".to_owned(),
        Err(fault) => format!("and modules.builtin could not be read ({})", fault.message),
    };
    Err(format!(
        "the kernel's unix_diag {modules_said} {builtin_said}, and a request for a Unix socket \
         would have the kernel load it"
    ))
}

/// The name and the parent of a process from its stat file.
pub(crate) fn comm_and_parent(stat: &str) -> Result<(String, i32), String> {
    // The name is in parentheses and may itself hold spaces and
    // parentheses, so the fields after it are counted from the last one.
    let (before, after) = stat
        .rsplit_once(')')
        .ok_or_else(|| "the stat file has no process name in parentheses".to_owned())?;
    let comm = before
        .split_once('(')
        .map(|(_, comm)| comm.to_owned())
        .ok_or_else(|| "the stat file has no process name in parentheses".to_owned())?;
    let parent = after
        .split_whitespace()
        .nth(1)
        .and_then(|field| field.parse::<i32>().ok())
        .ok_or_else(|| "the stat file has no field 4 (ppid)".to_owned())?;
    Ok((comm, parent))
}

// ── Reading the system ──────────────────────────────────────────────────────

/// Look for the process that holds the other end of `connection`, a
/// connected Unix socket.
pub(crate) fn search(connection: BorrowedFd<'_>) -> Result<Search, Fault> {
    let client_inode = inode_of(connection)?;
    let inode = u32::try_from(client_inode).map_err(|_| {
        Fault::failed(format!(
            "the connection's inode {client_inode} does not fit the 32 bits of udiag_ino"
        ))
    })?;
    let release = host::read_text(Path::new("/proc/sys/kernel/osrelease"));
    let builtin = release.and_then(|release| {
        host::read_text(
            &Path::new("/lib/modules")
                .join(release.trim())
                .join("modules.builtin"),
        )
    });
    unix_diag_in_kernel(&host::read_text(Path::new("/proc/modules")), &builtin)
        .map_err(Fault::not_available)?;
    let peer_inode = ask_for_peer(inode)?;
    Ok(Search {
        client_inode,
        peer: holders_of(u64::from(peer_inode))?,
    })
}

/// The inode of a descriptor's file, through `fstat` on a copy of it.
fn inode_of(fd: BorrowedFd<'_>) -> Result<u64, Fault> {
    let copy = fd
        .try_clone_to_owned()
        .map_err(|e| Fault::failed(format!("duplicating the connection's descriptor: {e}")))?;
    std::fs::File::from(copy)
        .metadata()
        .map(|metadata| metadata.ino())
        .map_err(|e| Fault::failed(format!("fstat on the connection's descriptor: {e}")))
}

fn diag_fault(step: &str, errno: rustix::io::Errno) -> Fault {
    let message = format!("{step} on a NETLINK_SOCK_DIAG socket: {errno}");
    match errno {
        rustix::io::Errno::AFNOSUPPORT | rustix::io::Errno::PROTONOSUPPORT => {
            Fault::not_available(message)
        }
        rustix::io::Errno::ACCESS | rustix::io::Errno::PERM => Fault::refused(message),
        _ => Fault::failed(message),
    }
}

fn ask_for_peer(inode: u32) -> Result<u32, Fault> {
    let socket = rustix::net::socket_with(
        AddressFamily::NETLINK,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC,
        Some(netlink::SOCK_DIAG),
    )
    .map_err(|e| diag_fault("socket", e))?;
    rustix::net::sendto(
        &socket,
        &diag_request(inode, SEQUENCE),
        SendFlags::empty(),
        &SocketAddrNetlink::new(0, 0),
    )
    .map_err(|e| diag_fault("sendto", e))?;
    let mut ready = [rustix::event::PollFd::new(
        &socket,
        rustix::event::PollFlags::IN,
    )];
    let wait = rustix::event::Timespec {
        tv_sec: ANSWER_WAIT.as_secs().cast_signed(),
        tv_nsec: 0,
    };
    let woken = rustix::event::poll(&mut ready, Some(&wait)).map_err(|e| diag_fault("poll", e))?;
    if woken == 0 {
        return Err(Fault::timed_out(format!(
            "the kernel did not answer the socket diagnostics request within {} second",
            ANSWER_WAIT.as_secs()
        )));
    }
    let mut answer = [0u8; ANSWER_ROOM];
    let (read, received) = rustix::net::recv(
        socket.as_fd(),
        &mut answer[..],
        RecvFlags::DONTWAIT | RecvFlags::TRUNC,
    )
    .map_err(|e| diag_fault("recv", e))?;
    peer_inode_in(&answer[..read], received, inode, SEQUENCE).map_err(|why| {
        Fault::failed(format!(
            "the kernel's socket diagnostics named no peer of socket {inode}: {why}"
        ))
    })
}

/// Every process with a descriptor of `socket:[inode]`, how many processes
/// were looked in, and how many of those could not be read.
pub(crate) fn holders_of(inode: u64) -> Result<Held, Fault> {
    let target = format!("socket:[{inode}]");
    let processes =
        std::fs::read_dir("/proc").map_err(|e| Fault::failed(format!("listing /proc: {e}")))?;
    let (mut holders, mut searched, mut not_readable) = (Vec::new(), 0u64, 0u64);
    for entry in processes.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<i32>().ok())
        else {
            continue;
        };
        match holds(&entry.path(), &target) {
            Ok(true) => {
                searched += 1;
                holders.push(holder(pid));
            }
            Ok(false) => searched += 1,
            // The process ended between the listing and the look.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => {
                searched += 1;
                not_readable += 1;
            }
        }
    }
    holders.sort_by_key(|h| h.pid);
    Ok(Held {
        inode,
        holders,
        processes_searched: searched,
        processes_not_readable: not_readable,
    })
}

/// Whether one of a process's descriptors is `target`. A descriptor closed
/// while it is looked at is one it no longer holds.
fn holds(process: &Path, target: &str) -> std::io::Result<bool> {
    let descriptors = std::fs::read_dir(process.join("fd"))?;
    Ok(descriptors
        .flatten()
        .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|link| link.as_os_str() == target)))
}

fn holder(pid: i32) -> Holder {
    let parsed = host::read_text(Path::new(&format!("/proc/{pid}/stat")))
        .map_err(|fault| fault.message)
        .and_then(|stat| comm_and_parent(&stat));
    match parsed {
        Ok((comm, parent)) => Holder {
            pid,
            ppid: Ok(parent),
            comm: Ok(comm),
        },
        Err(why) => Holder {
            pid,
            ppid: Err(why.clone()),
            comm: Err(why),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder(pid: i32, parent: i32, comm: &str) -> Holder {
        Holder {
            pid,
            ppid: Ok(parent),
            comm: Ok(comm.to_owned()),
        }
    }

    fn found(holders: Vec<Holder>) -> Held {
        Held {
            inode: 88_002,
            holders,
            processes_searched: 412,
            processes_not_readable: 160,
        }
    }

    #[test]
    fn the_request_is_a_header_and_a_unix_diag_req_in_the_hosts_byte_order() {
        let request = diag_request(0x0102_0304, 7);
        let word = |at: usize| u32::from_ne_bytes(request[at..at + 4].try_into().unwrap());
        let half = |at: usize| u16::from_ne_bytes(request[at..at + 2].try_into().unwrap());
        // nlmsghdr
        assert_eq!(word(0), 40);
        assert_eq!(half(4), 20, "SOCK_DIAG_BY_FAMILY");
        assert_eq!(half(6), 1, "NLM_F_REQUEST and no NLM_F_DUMP");
        assert_eq!(word(8), 7);
        assert_eq!(word(12), 0, "to the kernel");
        // unix_diag_req
        assert_eq!(request[16], 1, "AF_UNIX");
        assert_eq!((request[17], half(18)), (0, 0));
        assert_eq!(word(20), u32::MAX, "every state");
        assert_eq!(word(24), 0x0102_0304);
        assert_eq!(word(28), 4, "UDIAG_SHOW_PEER");
        assert_eq!((word(32), word(36)), (u32::MAX, u32::MAX), "no cookie");
    }

    /// An answer as `unix_diag_get_exact` writes it: A header, the
    /// `unix_diag_msg`, and the attributes given.
    fn answer(kind: u16, sequence: u32, inode: u32, attributes: &[(u16, &[u8])]) -> Vec<u8> {
        let mut body = vec![AF_UNIX, 1, 1, 0];
        body.extend_from_slice(&inode.to_ne_bytes());
        body.extend_from_slice(&[0xaa; 8]);
        for (kind, value) in attributes {
            let length = u16::try_from(4 + value.len()).unwrap();
            body.extend_from_slice(&length.to_ne_bytes());
            body.extend_from_slice(&kind.to_ne_bytes());
            body.extend_from_slice(value);
            body.resize(body.len().next_multiple_of(4), 0);
        }
        let mut out = Vec::new();
        out.extend_from_slice(
            &u32::try_from(HEADER_LEN + body.len())
                .unwrap()
                .to_ne_bytes(),
        );
        out.extend_from_slice(&kind.to_ne_bytes());
        out.extend_from_slice(&0u16.to_ne_bytes());
        out.extend_from_slice(&sequence.to_ne_bytes());
        out.extend_from_slice(&4242u32.to_ne_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn the_peer_is_read_from_its_attribute_among_others() {
        let peer = 88_002u32.to_ne_bytes();
        let good = answer(20, 1, 88_001, &[(2, &peer)]);
        assert_eq!(peer_inode_in(&good, good.len(), 88_001, 1), Ok(88_002));

        // A name of five bytes before it, padded to eight, and the flag bit
        // a kernel may set on a type.
        let named = answer(
            20,
            1,
            88_001,
            &[(0, b"@wl\0\0"), (0x4000 | 2, &peer), (4, &[0; 4])],
        );
        assert_eq!(peer_inode_in(&named, named.len(), 88_001, 1), Ok(88_002));
    }

    #[test]
    fn an_answer_that_is_cut_off_or_malformed_names_no_peer_and_says_why() {
        let peer = 88_002u32.to_ne_bytes();
        let good = answer(20, 1, 88_001, &[(2, &peer)]);
        let refused =
            |bytes: &[u8], received: usize| peer_inode_in(bytes, received, 88_001, 1).unwrap_err();

        assert!(refused(&good, good.len() + 16).contains("only 40 were read"));
        assert!(refused(&good[..10], 10).contains("shorter than a netlink header"));
        assert!(refused(&good[..30], 30).contains("length of 40 bytes, and 30 were read"));
        // The header's length cuts the attribute in half.
        let mut short = good.clone();
        short[0..4].copy_from_slice(&38u32.to_ne_bytes());
        assert!(refused(&short, short.len()).contains("an attribute"));

        let other = answer(20, 9, 88_001, &[(2, &peer)]);
        assert!(refused(&other, other.len()).contains("request 9"));
        let elsewhere = answer(20, 1, 5, &[(2, &peer)]);
        assert!(refused(&elsewhere, elsewhere.len()).contains("describes socket 5"));
        let done = answer(3, 1, 88_001, &[]);
        assert!(refused(&done, done.len()).contains("type 3"));

        let mut family = good.clone();
        family[16] = 2;
        assert!(refused(&family, family.len()).contains("address family 2"));

        let none = answer(20, 1, 88_001, &[(4, &[0; 4])]);
        assert!(refused(&none, none.len()).contains("no UNIX_DIAG_PEER"));
        let unaccepted = answer(20, 1, 88_001, &[(2, &0u32.to_ne_bytes())]);
        assert!(refused(&unaccepted, unaccepted.len()).contains("had not accepted"));
        let wide = answer(20, 1, 88_001, &[(2, &[1; 8])]);
        assert!(refused(&wide, wide.len()).contains("12 bytes long, not 8"));
        let mut zero = answer(20, 1, 88_001, &[(2, &peer)]);
        zero[32..34].copy_from_slice(&0u16.to_ne_bytes());
        assert!(refused(&zero, zero.len()).contains("length of 0 bytes"));

        // An error message carries the negative error number.
        let mut error = answer(2, 1, 0, &[]);
        error.truncate(HEADER_LEN);
        error.extend_from_slice(&(-2i32).to_ne_bytes());
        let length = u32::try_from(error.len()).unwrap();
        error[0..4].copy_from_slice(&length.to_ne_bytes());
        let said = refused(&error, error.len());
        assert!(said.contains("error 2"), "{said}");
    }

    #[test]
    fn the_request_is_sent_only_where_unix_diag_is_already_in_the_kernel() {
        let text = |t: &str| Ok(t.to_owned());
        let loaded = "tcp_diag 12288 0 - Live 0x0\nunix_diag 12288 0 - Live 0x0\n";
        assert!(unix_diag_in_kernel(&text(loaded), &text("")).is_ok());
        let builtin = "kernel/net/unix/unix.ko\nkernel/net/unix/unix_diag.ko\n";
        assert!(unix_diag_in_kernel(&text("snd 1 0 - Live 0x0\n"), &text(builtin)).is_ok());
        let no_modules = Err(Fault::not_available("/proc/modules does not exist"));
        assert!(unix_diag_in_kernel(&no_modules, &text("")).is_ok());

        // A module whose name only begins with it is another module.
        let why =
            unix_diag_in_kernel(&text("unix_diag_x 1 0 - Live 0x0\n"), &text("")).unwrap_err();
        assert!(why.contains("would have the kernel load it"), "{why}");
        let why = unix_diag_in_kernel(
            &text(""),
            &Err(Fault::not_available("modules.builtin does not exist")),
        )
        .unwrap_err();
        assert!(why.contains("modules.builtin could not be read"), "{why}");
    }

    #[test]
    fn one_holder_is_taken_whoever_made_the_socket() {
        // GNOME: The compositor made the socket and holds the other end.
        let gnome = found(vec![holder(2210, 1900, "gnome-shell")]);
        assert!(matches!(
            choose(&gnome, Some(2210)),
            Choice::Taken { pid: 2210, .. }
        ));
        // KWin: The wrapper made it, the compositor alone holds the end.
        let kwin = found(vec![holder(1317, 1309, "kwin_wayland")]);
        let Choice::Taken { pid, because } = choose(&kwin, Some(1309)) else {
            panic!("one holder is taken");
        };
        assert_eq!(pid, 1317);
        assert!(because.contains("the one process"), "{because}");
        assert!(matches!(
            choose(&kwin, None),
            Choice::Taken { pid: 1317, .. }
        ));
    }

    #[test]
    fn of_two_holders_the_child_of_the_socket_creator_is_taken_and_nothing_else() {
        let pair = found(vec![
            holder(1309, 1000, "kwin_wayland_wr"),
            holder(1317, 1309, "kwin_wayland"),
        ]);
        let Choice::Taken { pid, because } = choose(&pair, Some(1309)) else {
            panic!("the child is taken");
        };
        assert_eq!(pid, 1317);
        assert!(because.contains("a child of it"), "{because}");

        // The other is no child of the creator.
        let strangers = found(vec![holder(1309, 1000, "a"), holder(1400, 1, "b")]);
        let Choice::NoneTaken(why) = choose(&strangers, Some(1309)) else {
            panic!("none is taken");
        };
        assert!(why.contains("whose parent is 1"), "{why}");
        // The creator holds none of it, or is not known.
        assert!(matches!(
            choose(&pair, Some(77)),
            Choice::NoneTaken(why) if why.contains("neither")
        ));
        assert!(matches!(choose(&pair, None), Choice::NoneTaken(_)));
        // A parent that was not read decides nothing.
        let unread = found(vec![
            holder(1309, 1000, "a"),
            Holder {
                pid: 1317,
                ppid: Err("/proc/1317/stat does not exist".to_owned()),
                comm: Err("/proc/1317/stat does not exist".to_owned()),
            },
        ]);
        assert!(matches!(
            choose(&unread, Some(1309)),
            Choice::NoneTaken(why) if why.contains("was not read")
        ));
        // Three are too many, even with the creator and its child among them.
        let three = found(vec![
            holder(1309, 1000, "a"),
            holder(1317, 1309, "b"),
            holder(1318, 1309, "c"),
        ]);
        assert!(matches!(
            choose(&three, Some(1309)),
            Choice::NoneTaken(why) if why.starts_with("3 processes")
        ));
        // None at all says how many could not be read.
        let Choice::NoneTaken(why) = choose(&found(Vec::new()), Some(1309)) else {
            panic!("none is taken");
        };
        assert!(why.contains("160 of 412"), "{why}");
    }

    #[test]
    fn a_stat_file_gives_the_name_and_the_parent() {
        assert_eq!(
            comm_and_parent("1317 (kwin (way) land) S 1309 1317 1317 0 -1"),
            Ok(("kwin (way) land".to_owned(), 1309))
        );
        assert!(comm_and_parent("1317 (x) S").is_err());
        assert!(comm_and_parent("no name").is_err());
    }

    /// The whole search on a pair of connected sockets of this process: The
    /// holder of the other end is this process. Where `unix_diag` is not in
    /// the kernel, asking would load it, so the test is not run and says so.
    #[test]
    fn the_search_finds_this_process_on_the_other_end_of_a_pair() {
        let (near, far) = std::os::unix::net::UnixStream::pair().unwrap();
        match search(near.as_fd()) {
            Ok(found) => {
                let own = i32::try_from(std::process::id()).unwrap();
                assert_eq!(found.peer.inode, inode_of(far.as_fd()).unwrap());
                assert!(found.peer.holders.iter().any(|h| h.pid == own), "{found:?}");
                println!(
                    "the search found this process among {:?}",
                    found.peer.holders
                );
            }
            Err(fault) if fault.kind == FaultKind::NotAvailable => {
                println!("NOT RUN: {}", fault.message);
            }
            Err(fault) => panic!("{fault}"),
        }
    }
}
