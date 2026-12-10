//! Rows of a DMA-BUF, copied out through a read-only mapping.
//!
//! This is the one crate of lamco-dsi-tools that may use `unsafe`. The main
//! package forbids it, and a screen cast's buffer that the `PipeWire` client
//! library did not map can be read no other way: The library hands out the
//! buffer's descriptor as a number, and `mmap` and `ioctl` are unsafe
//! functions. What is here is as small as that job: One entry,
//! [`with_descriptor_of`], which examines the number a buffer's data block
//! gives for its descriptor and lends the descriptor to a closure as a
//! [`Lent`], and one thing a `Lent` can do, [`Lent::copy_rows`]. Nothing here
//! keeps a pixel, writes to the buffer, or duplicates or closes a
//! descriptor. The rows go back to the caller in a `Vec` and the mapping is
//! gone before `copy_rows` returns.
//!
//! No descriptor leaves this crate. A `Lent` has no public field and no way
//! to be made outside, the closure is given it by reference for a lifetime
//! the caller cannot name, and what it holds is never handed out. The main
//! package can therefore do one thing with a number: Have rows copied from
//! it, read-only, after the checks below.
//!
//! # The system calls made, and why each is sound
//!
//! [`with_descriptor_of`] makes a [`BorrowedFd`] from the number, which is
//! the first of the unsafe operations here and has its argument at the
//! function, and then, before the closure runs:
//!
//! 1. `fstatfs`, to read the type of the file system the descriptor is of. A
//!    DMA-BUF is a file of the kernel's `dmabuf` pseudo file system, whose
//!    type is `DMA_BUF_MAGIC`. Anything else is refused, so the calls below
//!    are only ever made on a DMA-BUF. A safe call: It reads into a structure
//!    of this process.
//! 2. `fstat`, to read the buffer's inode number and its size, which the
//!    kernel sets on a DMA-BUF's inode when the buffer is exported and never
//!    changes. A buffer smaller than the size its data block reported is
//!    refused: It is not the buffer that block describes. A safe call.
//!
//! [`Lent::copy_rows`] makes these, in this order:
//!
//! 1. `fstatfs` and `fstat` again. A descriptor that is no longer of the
//!    `dmabuf` file system, or no longer names the inode and the size
//!    examined when it was lent, is refused, and so is a plane that reaches
//!    past the buffer's size.
//! 2. `mmap(NULL, length, PROT_READ, MAP_SHARED, fd, 0)`. The kernel picks
//!    the address, so no mapping of this process is replaced. The mapping
//!    cannot be written through. Its length is no more than the buffer's
//!    size, and that size is fixed for a DMA-BUF's life, so every page of it
//!    stays backed: The fault a mapping of a file gets when the file is
//!    truncated under it cannot happen here.
//! 3. `ioctl(fd, DMA_BUF_IOCTL_SYNC, {DMA_BUF_SYNC_START | DMA_BUF_SYNC_READ})`,
//!    which tells the exporter that the CPU is about to read. The argument is
//!    one `u64` of flags, which the kernel reads and does not keep.
//! 4. The copy: One `memcpy` of the rows asked for, from the mapping into a
//!    `Vec` of this process, through raw pointers. No reference is made to
//!    the mapped memory, since its producer may write to it at any time; a
//!    row that is written while it is copied is a mix of two frames and
//!    still a row of bytes.
//! 5. The same `ioctl` with `DMA_BUF_SYNC_END | DMA_BUF_SYNC_READ`.
//! 6. `munmap` of exactly the range `mmap` returned. No pointer into it
//!    outlives the call: The copy is the only reader and has returned.
//!
//! # What a failed sync means
//!
//! For a DMA-BUF a refused `DMA_BUF_IOCTL_SYNC` is an error, at the start
//! and at the end alike: The rows are not handed back, since the exporter
//! was not told of the read as the kernel's interface asks. The call is
//! tried again when it was interrupted (`EINTR`, `EAGAIN`), as the kernel's
//! documentation says a caller must, up to [`SYNC_TRIES`] times.
//!
//! # What the tests here can and cannot show
//!
//! A memfd maps like a DMA-BUF and has no sync, so the tests copy from one
//! through the crate's private entry with the sync left out, and hold the
//! public entry to refusing it.
//!
//! # What is checked of the number, and what is not
//!
//! Checked, each time: The number is a descriptor that is open; it is of
//! the `dmabuf` file system; the buffer is at least as large as its data
//! block said (when the block said a size, which is not zero) and as the
//! plane to be read; and at the copy it still names the inode and size it
//! named when it was lent.
//!
//! Not checked, because nothing the kernel or the client library offers a
//! safe caller could check it:
//!
//! 1. That the number is the descriptor of the very data block the holder
//!    borrows. A wrong number that is another DMA-BUF of this process, at
//!    least as large as the size reported and as the plane, is read: Rows
//!    of that other buffer are copied. A DMA-BUF's inode number is its own,
//!    and a data block does not report one, so there is nothing to hold it
//!    to. A block that reports a size of zero is held to the plane alone.
//! 2. That the descriptor stays open while it is lent. That rests on the
//!    client library closing a buffer's descriptor only on the loop's
//!    thread, the thread the `process` callback runs on, and on the caller
//!    lending inside that callback. A thread that closed the number and
//!    opened another descriptor under it between the second `fstat` and
//!    the `mmap` would not be noticed. A reuse before that is, unless it is
//!    by a DMA-BUF of the same inode number and size: The file system type,
//!    the inode and the size are read again before each copy.
//! 3. That the plane's offset and stride are where the pixels are. They are
//!    the stream's description of the buffer and are held to the buffer's
//!    size, not to its contents.
//!
//! A wrong number cannot be written through, duplicated or closed: No code
//! here does any of the three, and no descriptor is handed out. Where `/dev/udmabuf` can be opened, a test
//! makes a real DMA-BUF from a memfd and reads it through the public entry,
//! which shows the file system type, the size, the mapping and both syncs
//! on the `udmabuf` exporter. What only a buffer of a graphics driver can
//! show is said in the main package's build plan: Whether that driver lets a
//! client map its buffers at all, what its sync costs, and that the rows
//! are where the stream's stride says they are.

#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

use std::ffi::c_void;
use std::fmt;
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::os::fd::{BorrowedFd, RawFd};
use std::ptr::NonNull;

use rustix::io::Errno;
use rustix::ioctl::{self, Opcode, Setter};
use rustix::mm::{MapFlags, ProtFlags};

/// How a buffer read through [`copy_rows`] was read, in the words a capture
/// records for it.
pub const READ_PATH: &str = "helper mmap, read-only, synced";

/// `DMA_BUF_MAGIC` of `linux/magic.h`: The type of the kernel's `dmabuf`
/// pseudo file system, "DMAB".
const DMA_BUF_MAGIC: u64 = 0x444d_4142;

/// `struct dma_buf_sync` of `linux/dma-buf.h`.
#[repr(C)]
struct DmaBufSync {
    flags: u64,
}

/// `DMA_BUF_IOCTL_SYNC`: `_IOW('b', 0, struct dma_buf_sync)`.
const DMA_BUF_IOCTL_SYNC: Opcode = ioctl::opcode::write::<DmaBufSync>(b'b', 0);

/// `DMA_BUF_SYNC_READ`, and the two ends of an access: `DMA_BUF_SYNC_START`
/// and `DMA_BUF_SYNC_END`.
const SYNC_READ: u64 = 1;
const SYNC_START: u64 = 0;
const SYNC_END: u64 = 4;

/// How often a sync that was interrupted is tried before it is given up.
pub const SYNC_TRIES: u32 = 8;

/// Where one plane of pixels is in a DMA-BUF, as the stream that delivered
/// the buffer described it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plane {
    /// Bytes from the start of the buffer to the plane's first row.
    pub offset: u64,
    /// Bytes the plane takes from there.
    pub size: u64,
    /// Bytes from the start of one row to the start of the next.
    pub stride: u32,
    /// Rows in the plane.
    pub height: u32,
}

/// Which of the two syncs around a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPhase {
    /// Before the copy: `DMA_BUF_SYNC_START`.
    Start,
    /// After it: `DMA_BUF_SYNC_END`.
    End,
}

/// Why no rows were handed back. Every `errno` is the kernel's number for
/// the call that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The number is no descriptor: Negative, or more than a descriptor can
    /// be.
    NoDescriptor {
        /// The number as it was given.
        raw: i64,
    },
    /// The descriptor could not be asked what it is.
    NotExamined {
        /// The call that failed, `fstatfs` or `fstat`.
        call: &'static str,
        /// The kernel's error number.
        errno: i32,
    },
    /// The descriptor is not a DMA-BUF, so nothing was mapped.
    NotDmaBuf {
        /// The type of the file system it is of.
        filesystem_type: u64,
    },
    /// A size mismatch: The DMA-BUF is smaller than its data block said the
    /// buffer is, so it is not the buffer that block describes.
    SmallerThanReported {
        /// The size the data block reported.
        reported: u64,
        /// The DMA-BUF's size, as `fstat` gave it.
        buffer_size: u64,
    },
    /// The descriptor no longer names what it named when it was lent: The
    /// number was closed and opened anew meanwhile.
    Changed,
    /// The plane has no rows: A stride or a height of zero.
    EmptyPlane {
        /// The stride given.
        stride: u32,
        /// The height given.
        height: u32,
    },
    /// The rows asked for are none, or not all inside the plane.
    RowsOutside {
        /// The first row asked for.
        first: u32,
        /// One past the last row asked for.
        end: u32,
        /// The plane's height.
        height: u32,
    },
    /// A size mismatch: The plane's size is less than its rows need.
    PlaneTooSmall {
        /// The size given.
        size: u64,
        /// What the height at the stride needs.
        needed: u64,
    },
    /// A size mismatch: The plane reaches past the end of the buffer.
    BeyondBuffer {
        /// The offset plus the size.
        needed: u64,
        /// The buffer's size, as `fstat` gave it.
        buffer_size: u64,
    },
    /// The plane's extent is more than this process can address.
    TooLargeToMap {
        /// The offset plus the size.
        bytes: u64,
    },
    /// `mmap` was refused.
    MapRefused {
        /// The kernel's error number.
        errno: i32,
    },
    /// `DMA_BUF_IOCTL_SYNC` was refused.
    SyncRefused {
        /// Which of the two.
        phase: SyncPhase,
        /// The kernel's error number.
        errno: i32,
    },
    /// `munmap` was refused. The rows were copied and are not handed back.
    UnmapRefused {
        /// The kernel's error number.
        errno: i32,
    },
}

fn os_words(errno: i32) -> std::io::Error {
    std::io::Error::from_raw_os_error(errno)
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NoDescriptor { raw } => write!(f, "{raw} is not a file descriptor"),
            Self::NotExamined { call, errno } => {
                write!(f, "{call} of the descriptor failed: {}", os_words(errno))
            }
            Self::NotDmaBuf { filesystem_type } => write!(
                f,
                "the descriptor is not a DMA-BUF: Its file system type is {filesystem_type:#x}, \
                 and a DMA-BUF's is {DMA_BUF_MAGIC:#x}"
            ),
            Self::SmallerThanReported {
                reported,
                buffer_size,
            } => write!(
                f,
                "size mismatch: The descriptor is a DMA-BUF of {buffer_size} bytes, and its data \
                 block reported a buffer of {reported}"
            ),
            Self::Changed => write!(
                f,
                "the descriptor no longer names the DMA-BUF it named when it was lent"
            ),
            Self::EmptyPlane { stride, height } => write!(
                f,
                "a plane of {height} row(s) at a stride of {stride} has no rows to copy"
            ),
            Self::RowsOutside { first, end, height } => write!(
                f,
                "rows {first} to {end} are not rows of a plane of {height}"
            ),
            Self::PlaneTooSmall { size, needed } => write!(
                f,
                "size mismatch: The plane is {size} bytes, and its rows at its stride need {needed}"
            ),
            Self::BeyondBuffer {
                needed,
                buffer_size,
            } => write!(
                f,
                "size mismatch: The plane ends {needed} bytes into a DMA-BUF of {buffer_size}"
            ),
            Self::TooLargeToMap { bytes } => {
                write!(f, "{bytes} bytes are more than this process can map")
            }
            Self::MapRefused { errno } => write!(
                f,
                "mmap of the DMA-BUF, read-only and shared, was refused: {}",
                os_words(errno)
            ),
            Self::SyncRefused { phase, errno } => write!(
                f,
                "DMA_BUF_IOCTL_SYNC at the {} of the read was refused: {}",
                match phase {
                    SyncPhase::Start => "start",
                    SyncPhase::End => "end",
                },
                os_words(errno)
            ),
            Self::UnmapRefused { errno } => {
                write!(f, "munmap of the DMA-BUF was refused: {}", os_words(errno))
            }
        }
    }
}

impl std::error::Error for Refused {}

/// What a buffer's data block says of its descriptor: The number, and the
/// size of the memory behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reported {
    /// The number the data block gives for its descriptor.
    pub raw: i64,
    /// The size the data block gives for its memory (`maxsize`). Zero when
    /// it gives none, in which case the buffer is held to the plane alone.
    pub max_size: u64,
}

/// A DMA-BUF's descriptor, lent for the length of one closure.
///
/// It can be made only by [`with_descriptor_of`], which has examined the
/// descriptor first, and it hands the descriptor to nobody: All it offers is
/// [`Lent::copy_rows`].
#[derive(Debug)]
pub struct Lent<'held> {
    descriptor: BorrowedFd<'held>,
    /// The inode and the size `fstat` gave when the descriptor was lent.
    inode: u64,
    buffer_size: u64,
}

/// What a descriptor names, held to being a DMA-BUF: Its inode number and
/// its size.
fn dma_buf_named(descriptor: BorrowedFd<'_>) -> Result<(u64, u64), Refused> {
    let filesystem = rustix::fs::fstatfs(descriptor).map_err(|errno| Refused::NotExamined {
        call: "fstatfs",
        errno: errno.raw_os_error(),
    })?;
    // The field's type differs by platform and C library, signed here and
    // unsigned there, and every one of them widens to this.
    let filesystem_type = u64::try_from(i128::from(filesystem.f_type)).unwrap_or(u64::MAX);
    if filesystem_type != DMA_BUF_MAGIC {
        return Err(Refused::NotDmaBuf { filesystem_type });
    }
    inode_and_size(descriptor)
}

/// The inode number and the size of what a descriptor names.
fn inode_and_size(descriptor: BorrowedFd<'_>) -> Result<(u64, u64), Refused> {
    let described = rustix::fs::fstat(descriptor).map_err(|errno| Refused::NotExamined {
        call: "fstat",
        errno: errno.raw_os_error(),
    })?;
    Ok((
        described.st_ino,
        u64::try_from(described.st_size).unwrap_or(0),
    ))
}

/// Examine the descriptor a buffer's data block names, and lend it to
/// `read` for as long as `read` runs.
///
/// `holder` is what keeps the descriptor open while this runs, and
/// `reported` is read from what the holder describes and nowhere else. The
/// crate has two kinds of caller: A `PipeWire` stream's reader, whose holder is
/// the borrow of the dequeued buffer, or of its data block, that it has for
/// the length of the stream's `process` callback; and a caller that made the
/// DMA-BUF itself, whose holder is the owned descriptor it lends, which it
/// keeps open for longer than the call.
///
/// # The contract
///
/// The compiler cannot check that `reported.raw` is the descriptor `holder`
/// holds. The main package forbids `unsafe` and could not call an `unsafe
/// fn`, so this is safe to call and holds the number to everything that can
/// be held: It is open, it is a DMA-BUF, and the buffer is no smaller than
/// its data block reported. The module's documentation lists what that
/// leaves unchecked. Whatever the number, nothing is written through it, it
/// is neither duplicated nor closed, and it does not leave this crate: The
/// closure gets a [`Lent`], which cannot be kept past the call.
///
/// # Errors
///
/// [`Refused::NoDescriptor`] for a number that is negative, which is what a
/// data block with no descriptor has, or beyond what a descriptor can be;
/// [`Refused::NotExamined`] when it is not open or cannot be asked what it
/// is; [`Refused::NotDmaBuf`]; and [`Refused::SmallerThanReported`]. `read`
/// is not called with any of them.
pub fn with_descriptor_of<Holder: ?Sized, Read, Out>(
    holder: &Holder,
    reported: Reported,
    read: Read,
) -> Result<Out, Refused>
where
    Read: for<'lent> FnOnce(&Lent<'lent>) -> Out,
{
    let _ = holder;
    let number = RawFd::try_from(reported.raw)
        .ok()
        .filter(|number| *number >= 0)
        .ok_or(Refused::NoDescriptor { raw: reported.raw })?;
    // SAFETY: `borrow_raw` needs the descriptor to stay open for the
    // lifetime it is given, and to be no `-1`. The number is not negative.
    // The borrow made here does not outlive this function: It is held by a
    // `Lent` that is dropped before the function returns and that the
    // closure sees only by a reference of a lifetime it cannot name. So the
    // descriptor has to stay open only for this call, which each kind of
    // caller ensures through `holder`, borrowed for the whole call:
    // - A buffer of a `PipeWire` stream, read from the buffer the caller holds
    //   dequeued: The client library owns that descriptor and closes it only
    //   when it removes the buffer from the stream, which it does on the
    //   loop's thread, the thread the `process` callback runs on. So for as
    //   long as the caller's borrow of the buffer lasts, which is inside that
    //   callback, nothing closes the descriptor.
    // - A DMA-BUF the caller allocated: `holder` is the `OwnedFd` whose
    //   number `reported` carries. A descriptor an `OwnedFd` holds is closed
    //   only when the `OwnedFd` is dropped, which the shared borrow of it
    //   prevents until this function has returned.
    let descriptor = unsafe { BorrowedFd::borrow_raw(number) };
    let (inode, buffer_size) = dma_buf_named(descriptor)?;
    if reported.max_size > buffer_size {
        return Err(Refused::SmallerThanReported {
            reported: reported.max_size,
            buffer_size,
        });
    }
    Ok(read(&Lent {
        descriptor,
        inode,
        buffer_size,
    }))
}

impl Lent<'_> {
    /// The buffer's size, as `fstat` gave it when the descriptor was lent.
    #[must_use]
    pub fn buffer_size(&self) -> u64 {
        self.buffer_size
    }

    /// Copy rows of a plane out of the DMA-BUF.
    ///
    /// The buffer is mapped read-only and shared, the copy is made between
    /// a `DMA_BUF_IOCTL_SYNC` that starts a read and one that ends it, and
    /// the mapping is removed. What comes back is `rows.len()` times
    /// `plane.stride` bytes: Row `rows.start` first, each row with its whole
    /// stride.
    ///
    /// # Errors
    ///
    /// A [`Refused`] for a plane or rows that do not fit, a descriptor that
    /// no longer names what it named when it was lent, and each system call
    /// that failed. Nothing is handed back with an error.
    pub fn copy_rows(&self, plane: &Plane, rows: Range<u32>) -> Result<Vec<u8>, Refused> {
        let extent = Extent::of(plane, rows)?;
        // The number may have been closed and opened anew since it was
        // lent, which the lifetime does not rule out for a wrong number.
        if dma_buf_named(self.descriptor)? != (self.inode, self.buffer_size) {
            return Err(Refused::Changed);
        }
        copy_mapped(self.descriptor, &extent, Bracket::Synced)
    }
}

/// Whether the copy is made between the two syncs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bracket {
    /// What a DMA-BUF gets, always.
    Synced,
    /// For the tests, which copy from a memfd: It maps as a DMA-BUF does and
    /// has no sync.
    #[cfg(test)]
    Unsynced,
}

/// What is mapped and what is copied, in bytes, worked out and checked
/// before any system call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Extent {
    /// From the start of the buffer to the end of the plane.
    map_length: usize,
    /// From the start of the buffer to the first row asked for.
    copy_from: usize,
    /// The rows asked for, each with its whole stride.
    copy_length: usize,
}

impl Extent {
    fn of(plane: &Plane, rows: Range<u32>) -> Result<Self, Refused> {
        if plane.stride == 0 || plane.height == 0 {
            return Err(Refused::EmptyPlane {
                stride: plane.stride,
                height: plane.height,
            });
        }
        if rows.start >= rows.end || rows.end > plane.height {
            return Err(Refused::RowsOutside {
                first: rows.start,
                end: rows.end,
                height: plane.height,
            });
        }
        let stride = u64::from(plane.stride);
        // Two 32-bit numbers multiplied fit in 64 bits.
        let needed = stride * u64::from(plane.height);
        if plane.size < needed {
            return Err(Refused::PlaneTooSmall {
                size: plane.size,
                needed,
            });
        }
        // An extent that wraps saturates, and is then too large like any
        // other that is.
        let end = plane.offset.saturating_add(plane.size);
        let too_large = Refused::TooLargeToMap { bytes: end };
        // A mapping's length is at most `isize::MAX`, which is also what a
        // pointer may be moved by.
        let map_length = usize::try_from(end)
            .ok()
            .filter(|length| isize::try_from(*length).is_ok())
            .ok_or(too_large)?;
        // Inside the plane, which is inside the mapping, so these fit.
        let copy_from = plane.offset + stride * u64::from(rows.start);
        let copy_length = stride * u64::from(rows.end - rows.start);
        Ok(Self {
            map_length,
            copy_from: usize::try_from(copy_from).map_err(|_| too_large)?,
            copy_length: usize::try_from(copy_length).map_err(|_| too_large)?,
        })
    }
}

/// A read-only mapping of the start of a descriptor's memory, removed when
/// this is dropped.
struct Mapping {
    start: NonNull<c_void>,
    length: usize,
}

impl Mapping {
    fn of(descriptor: BorrowedFd<'_>, length: usize) -> Result<Self, Refused> {
        // SAFETY: `mmap` is unsafe because a mapping at a fixed address can
        // replace memory in use, and because what is mapped can change under
        // whoever reads it. The address is null and `MAP_FIXED` is not set,
        // so the kernel picks a range nothing else uses. The protection is
        // `PROT_READ` alone, so nothing is written through the mapping. What
        // the memory holds may change at any time, which is why it is only
        // ever read through a raw pointer, in `copy_into`.
        let mapped = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                length,
                ProtFlags::READ,
                MapFlags::SHARED,
                descriptor,
                0,
            )
        };
        let refused = |errno: Errno| Refused::MapRefused {
            errno: errno.raw_os_error(),
        };
        let start = mapped.map_err(refused)?;
        // The kernel does not hand out address zero for a mapping it placed.
        NonNull::new(start)
            .map(|start| Self { start, length })
            .ok_or_else(|| refused(Errno::FAULT))
    }

    /// Copy `out.len()` bytes that begin `from` bytes into the mapping.
    /// Nothing is copied, and `false` comes back, when that range is not
    /// inside the mapping.
    fn copy_into(&self, from: usize, out: &mut [u8]) -> bool {
        let inside = from
            .checked_add(out.len())
            .is_some_and(|end| end <= self.length);
        if !inside {
            return false;
        }
        // SAFETY: `add` needs the result to be inside the allocation the
        // pointer is of, and the offset to be no more than `isize::MAX`.
        // `from` is no more than `self.length`, checked just above, which is
        // the length of the mapping `self.start` is the start of, and that
        // length was held to `isize::MAX` before the mapping was made.
        let source = unsafe { self.start.as_ptr().cast::<u8>().add(from) };
        // SAFETY: The source is `out.len()` readable bytes: The range is
        // inside the mapping, checked above, the mapping is `PROT_READ`, and
        // it is there until `self` is dropped or unmapped, which needs
        // `self` by value while this holds it by reference. Every page of it
        // is backed: The mapping is no longer than the descriptor's memory,
        // which for a DMA-BUF never shrinks, and the tests that map a memfd
        // do not shrink it. The destination is `out.len()` writable bytes
        // behind an exclusive borrow. The two do not overlap: One is memory
        // of this process's allocator, the other a mapping the kernel placed
        // where nothing was. Bytes have no alignment and no invalid value,
        // so a row its producer writes during the copy is still bytes; no
        // reference to the mapped memory is ever made.
        unsafe { std::ptr::copy_nonoverlapping(source, out.as_mut_ptr(), out.len()) };
        true
    }

    fn remove(&self) -> Result<(), Errno> {
        // SAFETY: `munmap` is unsafe because it invalidates every pointer
        // into the range. The range is exactly the one `mmap` returned for
        // this mapping, start and length. The only pointer ever made into
        // it is the one inside `copy_into`, which does not outlive that
        // call. Both callers, `unmap` and `drop`, run at most once for a
        // mapping, so the range is not removed twice.
        unsafe { rustix::mm::munmap(self.start.as_ptr(), self.length) }
    }

    /// Remove the mapping and say whether the kernel did.
    fn unmap(self) -> Result<(), Refused> {
        // Not dropped afterward, which would remove the range again.
        let mapping = ManuallyDrop::new(self);
        mapping.remove().map_err(|errno| Refused::UnmapRefused {
            errno: errno.raw_os_error(),
        })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // Reached when a step after the mapping failed. That failure is
        // what is reported, and nothing can be done about this one.
        let _ = self.remove();
    }
}

/// Tell the exporter that a read of the buffer by the CPU starts or ends.
fn sync(dma_buf: BorrowedFd<'_>, phase: SyncPhase) -> Result<(), Refused> {
    let flags = SYNC_READ
        | match phase {
            SyncPhase::Start => SYNC_START,
            SyncPhase::End => SYNC_END,
        };
    let mut last = Errno::INTR;
    for _ in 0..SYNC_TRIES {
        // SAFETY: `Setter::new` needs the opcode to be a valid one and the
        // input to be the type the kernel reads for it. The opcode is
        // `DMA_BUF_IOCTL_SYNC`, built as `_IOW('b', 0, struct dma_buf_sync)`
        // as `linux/dma-buf.h` defines it, and `DmaBufSync` is that
        // structure: One `__u64` of flags, `repr(C)`.
        let request =
            unsafe { Setter::<DMA_BUF_IOCTL_SYNC, DmaBufSync>::new(DmaBufSync { flags }) };
        // SAFETY: `ioctl` is unsafe because a request can make the kernel
        // read or write memory of the caller's. This request has the kernel
        // read eight bytes, which `request` owns for the length of the
        // call, and write nothing. The flags are a start or an end of a
        // read, which changes nothing a pointer of this process depends on.
        match unsafe { ioctl::ioctl(dma_buf, request) } {
            Ok(()) => return Ok(()),
            Err(errno) if errno == Errno::INTR || errno == Errno::AGAIN => last = errno,
            Err(errno) => {
                last = errno;
                break;
            }
        }
    }
    Err(Refused::SyncRefused {
        phase,
        errno: last.raw_os_error(),
    })
}

/// Map, sync, copy, sync, unmap. The public entry has held the descriptor to
/// being the DMA-BUF it was lent as before this is reached.
fn copy_mapped(
    descriptor: BorrowedFd<'_>,
    extent: &Extent,
    bracket: Bracket,
) -> Result<Vec<u8>, Refused> {
    let (_, buffer_size) = inode_and_size(descriptor)?;
    let needed = extent.map_length as u64;
    if needed > buffer_size {
        return Err(Refused::BeyondBuffer {
            needed,
            buffer_size,
        });
    }
    let mapping = Mapping::of(descriptor, extent.map_length)?;
    let synced = bracket == Bracket::Synced;
    if synced {
        sync(descriptor, SyncPhase::Start)?;
    }
    let mut rows = vec![0u8; extent.copy_length];
    let copied = mapping.copy_into(extent.copy_from, &mut rows);
    // The read that was started is ended whatever the copy came to.
    let ended = if synced {
        sync(descriptor, SyncPhase::End)
    } else {
        Ok(())
    };
    mapping.unmap()?;
    ended?;
    if copied {
        Ok(rows)
    } else {
        // `Extent::of` puts the rows inside the plane and the plane inside
        // the mapping, so this is not reached; it is a refusal and not a
        // panic all the same.
        Err(Refused::TooLargeToMap { bytes: needed })
    }
}

#[cfg(test)]
mod tests {
    use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};

    use rustix::fs::{MemfdFlags, SealFlags};
    use rustix::ioctl::{Ioctl, IoctlOutput};

    use super::*;

    const STRIDE: u32 = 256;
    const HEIGHT: u32 = 512;
    /// Two rows' worth of bytes in front of the plane.
    const OFFSET: u64 = 512;
    /// A multiple of every page size in use, which a `udmabuf` needs.
    const FILE_SIZE: u64 = 262_144;

    fn plane() -> Plane {
        Plane {
            offset: OFFSET,
            size: u64::from(STRIDE) * u64::from(HEIGHT),
            stride: STRIDE,
            height: HEIGHT,
        }
    }

    /// The byte a file of the tests holds at `position`: Its row in the high
    /// part and its column in the low, so that a copy from the wrong row or
    /// the wrong column reads as that.
    fn byte_at(position: u64) -> u8 {
        let in_plane = position.wrapping_sub(OFFSET);
        let row = in_plane / u64::from(STRIDE);
        let column = in_plane % u64::from(STRIDE);
        ((row * 7 + column * 3) % 251) as u8
    }

    /// A memfd of `FILE_SIZE` bytes, each `byte_at` its position, that may
    /// be sealed.
    fn memfd() -> OwnedFd {
        let file = rustix::fs::memfd_create(
            "lamco-dmabuf-read-test",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )
        .unwrap();
        let contents: Vec<u8> = (0..FILE_SIZE).map(byte_at).collect();
        let mut written = 0;
        while written < contents.len() {
            written += rustix::io::pwrite(&file, &contents[written..], written as u64).unwrap();
        }
        file
    }

    fn rows_expected(rows: Range<u32>) -> Vec<u8> {
        let from = OFFSET + u64::from(rows.start) * u64::from(STRIDE);
        let to = OFFSET + u64::from(rows.end) * u64::from(STRIDE);
        (from..to).map(byte_at).collect()
    }

    #[test]
    fn the_sync_request_is_the_kernels_number_for_it() {
        // _IOW('b', 0, 8 bytes): Direction write in the top two bits, the
        // size, the group and the number.
        assert_eq!(u64::from(DMA_BUF_IOCTL_SYNC), 0x4008_6200);
        assert_eq!(size_of::<DmaBufSync>(), 8);
        assert_eq!(READ_PATH, "helper mmap, read-only, synced");
    }

    #[test]
    fn rows_and_strides_come_to_the_bytes_to_map_and_to_copy() {
        let whole = Extent::of(&plane(), 0..HEIGHT).unwrap();
        assert_eq!(
            whole,
            Extent {
                map_length: 512 + 256 * 512,
                copy_from: 512,
                copy_length: 256 * 512,
            }
        );
        // Three rows from the middle: The mapping is the same, since it
        // starts at the buffer's start, and the copy is those rows alone.
        let some = Extent::of(&plane(), 100..103).unwrap();
        assert_eq!(
            (some.map_length, some.copy_from, some.copy_length),
            (512 + 256 * 512, 512 + 100 * 256, 3 * 256)
        );
        // The last row ends where the plane does.
        let last = Extent::of(&plane(), HEIGHT - 1..HEIGHT).unwrap();
        assert_eq!(last.copy_from + last.copy_length, last.map_length);
        // A plane with more bytes than its rows need is mapped as far as it
        // says it goes, and no row is beyond its height.
        let padded = Plane {
            size: plane().size + 4096,
            ..plane()
        };
        assert_eq!(
            Extent::of(&padded, 0..1).unwrap().map_length,
            512 + 256 * 512 + 4096
        );
    }

    #[test]
    fn a_plane_or_rows_that_do_not_fit_are_refused_before_anything_is_mapped() {
        let of = |plane: Plane, rows: Range<u32>| Extent::of(&plane, rows).unwrap_err();
        assert_eq!(
            of(
                Plane {
                    stride: 0,
                    ..plane()
                },
                0..1
            ),
            Refused::EmptyPlane {
                stride: 0,
                height: HEIGHT
            }
        );
        assert_eq!(
            of(
                Plane {
                    height: 0,
                    ..plane()
                },
                0..1
            ),
            Refused::EmptyPlane {
                stride: STRIDE,
                height: 0
            }
        );
        // No rows, rows the wrong way round, and a row past the last.
        let reversed = Range { start: 9, end: 3 };
        for rows in [5..5, reversed, 0..HEIGHT + 1, HEIGHT..HEIGHT + 1] {
            assert_eq!(
                of(plane(), rows.clone()),
                Refused::RowsOutside {
                    first: rows.start,
                    end: rows.end,
                    height: HEIGHT
                }
            );
        }
        // One byte short of its rows.
        assert_eq!(
            of(
                Plane {
                    size: plane().size - 1,
                    ..plane()
                },
                0..1
            ),
            Refused::PlaneTooSmall {
                size: plane().size - 1,
                needed: plane().size
            }
        );
        // An extent that does not fit in an address, and one that wraps.
        let huge = Plane {
            offset: u64::MAX - 10,
            ..plane()
        };
        assert_eq!(of(huge, 0..1), Refused::TooLargeToMap { bytes: u64::MAX });
        let largest = Plane {
            offset: 0,
            size: u64::from(u32::MAX) * u64::from(u32::MAX),
            stride: u32::MAX,
            height: u32::MAX,
        };
        assert!(matches!(of(largest, 0..1), Refused::TooLargeToMap { .. }));
    }

    fn reported(raw: i64, max_size: u64) -> Reported {
        Reported { raw, max_size }
    }

    /// The entry, with a closure that holds what it was lent to the size
    /// of the files of these tests.
    fn lend(holder: &impl AsRawFd, max_size: u64) -> Result<(), Refused> {
        with_descriptor_of(
            holder,
            reported(i64::from(holder.as_raw_fd()), max_size),
            |lent| assert_eq!(lent.buffer_size(), FILE_SIZE),
        )
    }

    #[test]
    fn a_number_that_is_no_descriptor_is_refused_before_anything_is_asked_of_it() {
        let holder = ();
        let never = |_: &Lent<'_>| panic!("nothing was lent");
        assert_eq!(
            with_descriptor_of(&holder, reported(-1, 0), never).unwrap_err(),
            Refused::NoDescriptor { raw: -1 }
        );
        let beyond = i64::from(i32::MAX) + 1;
        assert_eq!(
            with_descriptor_of(&holder, reported(beyond, 0), never).unwrap_err(),
            Refused::NoDescriptor { raw: beyond }
        );
        // A number no descriptor of this process has: The highest there is.
        let closed = with_descriptor_of(&holder, reported(i64::from(i32::MAX), 0), never);
        assert_eq!(
            closed.unwrap_err(),
            Refused::NotExamined {
                call: "fstatfs",
                errno: Errno::BADF.raw_os_error()
            }
        );
    }

    #[test]
    fn a_descriptor_that_is_open_and_no_dma_buf_is_lent_to_nobody() {
        // A wrong number that is some other file of this process: A memfd,
        // a device.
        let file = memfd();
        let null = std::fs::File::open("/dev/null").unwrap();
        for wrong in [file.as_raw_fd(), null.as_raw_fd()] {
            let refused = with_descriptor_of(&file, reported(i64::from(wrong), 0), |_| {
                panic!("a descriptor that is no DMA-BUF was lent")
            })
            .unwrap_err();
            assert!(
                matches!(refused, Refused::NotDmaBuf { filesystem_type } if filesystem_type != DMA_BUF_MAGIC),
                "{refused}"
            );
            assert!(refused.to_string().contains("is not a DMA-BUF"));
        }
    }

    #[test]
    fn two_files_are_told_apart_by_inode_and_one_file_reads_the_same_twice() {
        // What a `Lent` is held to at each copy: A descriptor that was
        // closed and opened as another file names another inode.
        let (first, second) = (memfd(), memfd());
        let named = |file: &OwnedFd| inode_and_size(file.as_fd()).unwrap();
        assert_eq!(named(&first), named(&first));
        assert_eq!(named(&first).1, FILE_SIZE);
        assert_ne!(named(&first).0, named(&second).0);
    }

    #[test]
    fn the_rows_asked_for_are_copied_from_a_memfd_and_no_others() {
        let file = memfd();
        for rows in [0..1, 0..HEIGHT, 100..103, HEIGHT - 2..HEIGHT] {
            let extent = Extent::of(&plane(), rows.clone()).unwrap();
            let copied = copy_mapped(file.as_fd(), &extent, Bracket::Unsynced).unwrap();
            assert_eq!(copied.len(), rows.len() * STRIDE as usize);
            assert_eq!(copied, rows_expected(rows));
        }
    }

    #[test]
    fn a_sync_that_is_refused_is_an_error_and_hands_back_no_rows() {
        // A memfd has no such request, which is the one way to see a
        // refused sync without a driver that refuses one.
        let file = memfd();
        let extent = Extent::of(&plane(), 0..4).unwrap();
        let refused = copy_mapped(file.as_fd(), &extent, Bracket::Synced).unwrap_err();
        let Refused::SyncRefused { phase, errno } = refused else {
            panic!("expected a refused sync, got {refused}");
        };
        assert_eq!(phase, SyncPhase::Start);
        assert_eq!(errno, Errno::NOTTY.raw_os_error());
        assert!(
            refused
                .to_string()
                .starts_with("DMA_BUF_IOCTL_SYNC at the start of the read was refused")
        );
    }

    #[test]
    fn a_plane_that_reaches_past_the_end_of_the_memory_is_a_size_mismatch() {
        let file = memfd();
        let beyond = Plane {
            offset: FILE_SIZE - 1024,
            ..plane()
        };
        let extent = Extent::of(&beyond, 0..1).unwrap();
        assert_eq!(
            copy_mapped(file.as_fd(), &extent, Bracket::Unsynced).unwrap_err(),
            Refused::BeyondBuffer {
                needed: FILE_SIZE - 1024 + plane().size,
                buffer_size: FILE_SIZE
            }
        );
    }

    #[test]
    fn every_refusal_says_in_words_what_was_refused() {
        let said = |refused: Refused| refused.to_string();
        assert_eq!(
            said(Refused::NoDescriptor { raw: -1 }),
            "-1 is not a file descriptor"
        );
        assert!(said(Refused::MapRefused { errno: 13 }).starts_with("mmap of the DMA-BUF"));
        assert!(said(Refused::PlaneTooSmall { size: 1, needed: 2 }).starts_with("size mismatch"));
        assert!(
            said(Refused::BeyondBuffer {
                needed: 2,
                buffer_size: 1
            })
            .starts_with("size mismatch")
        );
        assert!(
            said(Refused::SyncRefused {
                phase: SyncPhase::End,
                errno: 5
            })
            .contains("at the end of the read")
        );
        assert!(said(Refused::UnmapRefused { errno: 22 }).starts_with("munmap"));
        assert_eq!(
            said(Refused::SmallerThanReported {
                reported: 8_294_400,
                buffer_size: 4096
            }),
            "size mismatch: The descriptor is a DMA-BUF of 4096 bytes, and its data block \
             reported a buffer of 8294400"
        );
        assert!(said(Refused::Changed).contains("no longer names the DMA-BUF"));
        assert!(
            said(Refused::NotExamined {
                call: "fstatfs",
                errno: 9
            })
            .starts_with("fstatfs of the descriptor failed")
        );
    }

    /// `struct udmabuf_create` of `linux/udmabuf.h`.
    #[repr(C)]
    struct UdmabufCreate {
        memfd: u32,
        flags: u32,
        offset: u64,
        size: u64,
    }

    /// `UDMABUF_CREATE`: `_IOW('u', 0x42, struct udmabuf_create)`, which
    /// answers with a new descriptor, the DMA-BUF.
    struct CreateUdmabuf(UdmabufCreate);

    // SAFETY: The opcode is the one `linux/udmabuf.h` defines for the
    // structure `as_ptr` points at, which the kernel reads and does not
    // write (`IS_MUTATING` is false), and the pointer is to a field of
    // `self`, which outlives the call.
    unsafe impl Ioctl for CreateUdmabuf {
        type Output = IoctlOutput;

        const IS_MUTATING: bool = false;

        fn opcode(&self) -> Opcode {
            ioctl::opcode::write::<UdmabufCreate>(b'u', 0x42)
        }

        fn as_ptr(&mut self) -> *mut c_void {
            (&raw mut self.0).cast()
        }

        unsafe fn output_from_ptr(
            out: IoctlOutput,
            _: *mut c_void,
        ) -> rustix::io::Result<Self::Output> {
            Ok(out)
        }
    }

    /// A real DMA-BUF over the memory of `file`, from the kernel's `udmabuf`
    /// driver, or why there is none on this machine.
    fn udmabuf_over(file: &OwnedFd) -> Result<OwnedFd, String> {
        let device = std::fs::File::open("/dev/udmabuf")
            .map_err(|error| format!("/dev/udmabuf could not be opened: {error}"))?;
        // The driver takes only memory that cannot shrink under it.
        rustix::fs::fcntl_add_seals(file, SealFlags::SHRINK)
            .map_err(|errno| format!("sealing the memfd: {errno}"))?;
        let create = CreateUdmabuf(UdmabufCreate {
            memfd: u32::try_from(file.as_raw_fd()).unwrap(),
            flags: 0,
            offset: 0,
            size: FILE_SIZE,
        });
        // SAFETY: The request has the kernel read the structure `create`
        // owns, which names a memfd that is open, and write nothing.
        let made = unsafe { ioctl::ioctl(&device, create) }
            .map_err(|errno| format!("UDMABUF_CREATE: {errno}"))?;
        // SAFETY: The kernel answered the request with a descriptor it just
        // made for this process, which nothing else owns.
        Ok(unsafe { OwnedFd::from_raw_fd(made) })
    }

    #[test]
    fn a_real_dma_buf_from_udmabuf_is_read_through_the_public_entry() {
        let file = memfd();
        let dma_buf = match udmabuf_over(&file) {
            Ok(dma_buf) => dma_buf,
            Err(why) => {
                // Not a pass of what the test is for, and said so.
                eprintln!("NOT RUN, no DMA-BUF could be made on this machine: {why}");
                return;
            }
        };
        let whole = reported(i64::from(dma_buf.as_raw_fd()), FILE_SIZE);
        for rows in [0..HEIGHT, 100..103, HEIGHT - 1..HEIGHT] {
            let copied = with_descriptor_of(&dma_buf, whole, |lent| {
                lent.copy_rows(&plane(), rows.clone())
            });
            assert_eq!(copied.unwrap().unwrap(), rows_expected(rows));
        }
        // The buffer's size is the kernel's, so a plane past its end is
        // refused on a DMA-BUF as it is on a file.
        let beyond = Plane {
            offset: FILE_SIZE - 1024,
            ..plane()
        };
        assert_eq!(
            with_descriptor_of(&dma_buf, whole, |lent| lent.copy_rows(&beyond, 0..1))
                .unwrap()
                .unwrap_err(),
            Refused::BeyondBuffer {
                needed: FILE_SIZE - 1024 + plane().size,
                buffer_size: FILE_SIZE
            }
        );
        // A `Lent` whose descriptor names another DMA-BUF than it was lent
        // as, which is what a number that was closed and opened anew is.
        let other_file = memfd();
        if let Ok(other) = udmabuf_over(&other_file) {
            let (inode, buffer_size) = dma_buf_named(other.as_fd()).unwrap();
            let stale = Lent {
                descriptor: dma_buf.as_fd(),
                inode,
                buffer_size,
            };
            assert_eq!(
                stale.copy_rows(&plane(), 0..1).unwrap_err(),
                Refused::Changed
            );
        }
        assert_eq!(lend(&dma_buf, FILE_SIZE), Ok(()));
        // A data block that reported no size is held to the plane alone.
        assert_eq!(lend(&dma_buf, 0), Ok(()));
        // A wrong number that is a DMA-BUF, and a smaller one than the
        // buffer its data block describes: Refused, and lent to nobody.
        assert_eq!(
            lend(&dma_buf, FILE_SIZE + 1).unwrap_err(),
            Refused::SmallerThanReported {
                reported: FILE_SIZE + 1,
                buffer_size: FILE_SIZE
            }
        );
        eprintln!(
            "RAN on a DMA-BUF of the udmabuf driver: fstatfs, fstat, mmap, both syncs, munmap, \
             and the refusal of a buffer smaller than reported"
        );
    }
}
