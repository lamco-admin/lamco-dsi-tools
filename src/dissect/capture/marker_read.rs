//! What a capture route reads of a buffer's pixels, and all it keeps of them.
//!
//! No capture route reads a buffer's contents unless it is asked to with
//! `--read-markers`. When it is, each buffer is searched for a screen marker
//! (`crate::screen_marker`) and one `marker_read` record is written for it:
//! The counter that was decoded, where the marker was found, a confidence,
//! what memory the pixels were read from, and how long the reading took. No
//! pixel is stored, and a buffer whose memory could not be read is a record
//! too, with the reason in the place of a result.
//!
//! A buffer that was searched and in which no marker was decoded also has
//! figures of what its rows held ([`RowsHeld`]), counted in the same pass
//! over the bytes the search had in hand: How many pixels were zero, the one
//! value every pixel had where they all had one, how many distinct values
//! there were up to [`DISTINCT_COUNTED_TO`], the smallest and largest byte in
//! each of the four places of a pixel, and how many rows were the first row
//! again. None of them says where in the buffer a value stood or how often
//! one stood there, so no image can be rebuilt from them: A position, a
//! histogram and a value of a row are what an image is made of, and none is
//! kept.
//!
//! Reading is done without mapping memory in this crate, which forbids
//! `unsafe`. A buffer of the two Wayland protocols is a `wl_shm` pool the
//! instrument made over a file of its own, and is read back through that
//! file ([`PoolReader`]). A buffer of a screen cast is read where the
//! `PipeWire` client library mapped it, through the slice its safe interface
//! hands out ([`look_in`]): Memory buffers always, and a DMA-BUF only when
//! its producer marked it as memory a client may map and its layout is not
//! named as other than rows of pixels. A DMA-BUF the library did not map,
//! of a stream whose format is fixed on the linear modifier, is read through
//! rows that the helper crate copies out of a mapping of its own
//! ([`look_through_rows`]): That crate is the one place with `unsafe` code,
//! and what it hands back is a copy of the rows asked for, which is searched
//! here and dropped. What neither mapped is recorded as not read, with the
//! data flags it came with.

use std::fs::File;
use std::ops::Range;
use std::os::unix::fs::FileExt;

use super::drm_modifier::Layout;
use crate::record::{Kind, Native, Record, Resource};
use crate::screen_marker::{self, Frame, PixelLayout, Place, Reading};
use crate::timing::{self, ClockSource, Stamp};

/// The member one buffer's reading is recorded under, and the member that
/// says pixel reading was on. The lenses know both by these names.
pub(crate) const MEMBER: &str = crate::capture::MARKER_READ_MEMBER;
pub(crate) const STATEMENT: &str = crate::capture::PIXEL_READING_MEMBER;

/// What a buffer of a Wayland capture protocol is read from.
pub(crate) const OWN_POOL: &str =
    "the instrument's own wl_shm pool, read through the file behind it";

/// Why a DMA-BUF the client library left unmapped was not read. The reason
/// a record holds goes on to name the data flags the buffer came with
/// (`pipewire_stream::why_not_read`).
pub(crate) const DMA_BUF_NOT_MAPPABLE: &str = "DMA-BUF not mappable: The PipeWire client library did not map it, as it does not for one \
     its producer did not mark as memory a client may map";

/// The path a screen cast's buffer was read through where the client library
/// mapped it, as a reading's `read_path` names it.
pub(crate) const LIBRARY_PATH: &str = "mapping of the PipeWire client library";

/// The path a linear DMA-BUF the client library left unmapped is read
/// through: The helper crate's words for what it does, which a test of the
/// stream reader holds to the helper's own constant.
pub(crate) const HELPER_PATH: &str = "helper mmap, read-only, synced";

/// The path a DMA-BUF the instrument allocated through libgbm is read
/// through, as a reading's `read_path` names it: libgbm's own mapping.
pub(crate) const GBM_MAP_PATH: &str = "libgbm map (gbm_bo_map), read-only";

/// Why a DMA-BUF is not read through the helper crate, when it is not: The
/// portal's decision for a buffer the client library left unmapped. Only a
/// buffer whose layout is the linear modifier is, and only while the helper
/// is allowed (`--no-dmabuf-map` turns it off). A layout that is not rows of
/// pixels is never read; one that names no modifier but the implicit one is
/// the driver's own, and is not read this way either.
#[cfg_attr(
    not(any(test, feature = "pipewire")),
    expect(
        dead_code,
        reason = "decides for the screen cast's stream reader, which is in a build only with the \
                  pipewire feature"
    )
)]
pub(crate) fn through_helper(layout: &Layout, allowed: bool) -> Result<(), String> {
    if let Some(not_rows) = layout.why_not_rows() {
        return Err(not_rows);
    }
    if *layout != Layout::Linear {
        return Err(format!(
            "{}, and only a buffer on the linear modifier is read through the instrument's helper",
            layout.in_words()
        ));
    }
    if !allowed {
        return Err(
            "--no-dmabuf-map: The instrument's helper maps no DMA-BUF, so this one is not read"
                .to_owned(),
        );
    }
    Ok(())
}

/// Why a DMA-BUF the instrument allocated through libgbm is not read through
/// libgbm's own mapping, when it is not. libgbm maps a buffer of any
/// modifier as linear rows, transferring a tiled one or one whose memory is
/// elsewhere, so the layout decides nothing here: Only `--no-dmabuf-map`
/// turns the reading off, as it turns off the helper on the portal route.
#[cfg_attr(
    not(any(test, feature = "dmabuf")),
    expect(
        dead_code,
        reason = "decides for the buffers libgbm allocated, which are in a build only with the \
                  dmabuf feature"
    )
)]
pub(crate) fn through_gbm_map(allowed: bool) -> Result<(), String> {
    if allowed {
        Ok(())
    } else {
        Err(
            "--no-dmabuf-map: The instrument maps no DMA-BUF, so this one, which it allocated \
             through libgbm, is not read"
                .to_owned(),
        )
    }
}

/// Rows of a buffer copied out to be searched: The bytes, and the stride
/// they are laid out at, which is the stride of the mapping they were read
/// through and need not be the buffer's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rows {
    pub bytes: Vec<u8>,
    pub stride: u32,
}

/// The size and pixel format of a buffer, as its protocol described it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Geometry {
    pub width: u32,
    pub height: u32,
    /// Bytes from the start of one row to the start of the next.
    pub stride: u32,
    /// The format's name, as `wl_shm` or SPA gives it.
    pub format: String,
}

/// What looking at one buffer gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The pixels were read, with what was found in them.
    Read(Reading),
    /// The pixels were not read, with why.
    NotRead(String),
}

/// One buffer looked at for a marker: The outcome and what it cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Looked {
    pub outcome: Outcome,
    pub pixel_format: Option<String>,
    /// Bytes copied out of the buffer to read it. Nothing is copied from
    /// memory that is already mapped.
    pub bytes_copied: u64,
    /// When the reading began and ended, on the instrument's clock.
    pub started_ns: u64,
    pub ended_ns: u64,
    /// The path a buffer was read through, or was tried through and
    /// refused: The portal route's paths, and ext-image-copy's for a DMA-BUF.
    /// Nothing where no path was tried, and for a buffer of the instrument's
    /// own pool, which has one.
    pub read_path: Option<&'static str>,
    /// The stride libgbm's mapping laid the rows out at, for a buffer read
    /// through it. Nothing for every other path.
    pub map_stride: Option<u32>,
    /// What the rows searched held, for a buffer that was searched and in
    /// which no marker was decoded, or why it was not counted. Nothing for a
    /// buffer decoded or not read.
    pub rows_held: Option<Result<RowsHeld, String>>,
}

impl Looked {
    fn ended(outcome: Outcome, format: Option<&str>, bytes_copied: u64, started_ns: u64) -> Self {
        Self::ended_holding(outcome, None, format, bytes_copied, started_ns)
    }

    /// A reading that ended with figures of the rows searched. They were
    /// counted before this, so their cost is inside the reading's stamps.
    fn ended_holding(
        outcome: Outcome,
        rows_held: Option<Result<RowsHeld, String>>,
        format: Option<&str>,
        bytes_copied: u64,
        started_ns: u64,
    ) -> Self {
        Self {
            outcome,
            pixel_format: format.map(str::to_owned),
            bytes_copied,
            started_ns,
            ended_ns: timing::monotonic_now_ns(),
            read_path: None,
            map_stride: None,
            rows_held,
        }
    }

    fn through(mut self, path: &'static str) -> Self {
        self.read_path = Some(path);
        self
    }

    /// Where the marker was, when one was decoded: The place the next buffer
    /// is looked at first.
    fn decoded_at(&self) -> Option<Place> {
        match self.outcome {
            Outcome::Read(Reading::Decoded { place, .. }) => Some(place),
            _ => None,
        }
    }
}

/// How many distinct pixel values are counted. Past it the count stops and is
/// stated as more than this.
pub(crate) const DISTINCT_COUNTED_TO: u32 = 256;

/// How many distinct pixel values the rows held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Distinct {
    Counted(u32),
    /// More than [`DISTINCT_COUNTED_TO`]: Counting stopped there.
    MoreThan(u32),
}

/// Figures of what the rows of a buffer held, from which no image can be
/// rebuilt: Counts over the whole buffer, the bounds of each byte of a
/// pixel, and a value only where every pixel had it, which is one color.
/// No figure belongs to a place in the buffer, and none says how often a
/// value other than zero stood there.
///
/// A pixel is the four bytes `width` of a row holds in order, and the bytes
/// a stride holds past them are not looked at. The four places of a pixel
/// are in the order of the bytes in memory; which color each is, is what the
/// record's `pixel_format` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowsHeld {
    /// The rows searched: Every row of the buffer.
    pub rows: u32,
    pub pixels: u64,
    /// Pixels whose four bytes are all zero.
    pub all_zero: u64,
    /// Pixels whose three color bytes are zero, whatever the fourth holds.
    /// Those of `all_zero` are among them.
    pub color_zero: u64,
    /// The four bytes every pixel had, when every pixel had the same.
    pub only_value: Option<[u8; 4]>,
    pub distinct: Distinct,
    /// The smallest and the largest byte in each of the four places.
    pub byte_min: [u8; 4],
    pub byte_max: [u8; 4],
    /// Rows that are byte for byte the first row searched, the first among
    /// them.
    pub rows_like_first: u32,
}

/// The counts of [`RowsHeld`] while a buffer is gone through, one pixel at a
/// time. A pixel the same as the one before it changes nothing but the
/// counts, which keeps a buffer of one color cheap.
struct Tally {
    colors: [usize; 3],
    all_zero: u64,
    color_zero: u64,
    byte_min: [u8; 4],
    byte_max: [u8; 4],
    /// The distinct values seen, in order, up to the most counted.
    seen: Vec<u32>,
    more_than_counted: bool,
    /// The pixel before this one, and whether it was zero in all four bytes
    /// and in its colors.
    previous: Option<(u32, bool, bool)>,
}

impl Tally {
    fn new(colors: [usize; 3]) -> Self {
        Self {
            colors,
            all_zero: 0,
            color_zero: 0,
            byte_min: [u8::MAX; 4],
            byte_max: [0; 4],
            seen: Vec::new(),
            more_than_counted: false,
            previous: None,
        }
    }

    fn pixel(&mut self, bytes: [u8; 4]) {
        let value = u32::from_le_bytes(bytes);
        let (zero, colors_zero) = match self.previous {
            Some((before, zero, colors_zero)) if before == value => (zero, colors_zero),
            _ => self.changed_to(bytes, value),
        };
        self.all_zero += u64::from(zero);
        self.color_zero += u64::from(colors_zero);
    }

    /// A pixel that differs from the one before it.
    fn changed_to(&mut self, bytes: [u8; 4], value: u32) -> (bool, bool) {
        let zero = value == 0;
        let colors_zero = self.colors.iter().all(|&at| bytes[at] == 0);
        self.previous = Some((value, zero, colors_zero));
        for (at, byte) in bytes.into_iter().enumerate() {
            self.byte_min[at] = self.byte_min[at].min(byte);
            self.byte_max[at] = self.byte_max[at].max(byte);
        }
        if !self.more_than_counted
            && let Err(at) = self.seen.binary_search(&value)
        {
            if self.seen.len() >= DISTINCT_COUNTED_TO as usize {
                self.more_than_counted = true;
                self.seen.clear();
            } else {
                self.seen.insert(at, value);
            }
        }
        (zero, colors_zero)
    }
}

/// What the rows of a whole frame held, or why they were not counted.
fn rows_held(frame: &Frame<'_>) -> Result<RowsHeld, String> {
    if !frame.is_whole() {
        return Err(format!(
            "the rows in hand are {} bytes, fewer than {} by {} pixels at a stride of {} need",
            frame.bytes.len(),
            frame.width,
            frame.height,
            frame.stride
        ));
    }
    let (row_bytes, stride) = (frame.width as usize * 4, frame.stride as usize);
    let row = |y: usize| &frame.bytes[y * stride..y * stride + row_bytes];
    let first = row(0);
    let mut tally = Tally::new(frame.layout.color_bytes());
    let mut rows_like_first = 0u32;
    for y in 0..frame.height as usize {
        let bytes = row(y);
        rows_like_first += u32::from(bytes == first);
        for pixel in bytes.as_chunks::<4>().0 {
            tally.pixel(*pixel);
        }
    }
    let distinct = if tally.more_than_counted {
        Distinct::MoreThan(DISTINCT_COUNTED_TO)
    } else {
        Distinct::Counted(tally.seen.len() as u32)
    };
    Ok(RowsHeld {
        rows: frame.height,
        pixels: u64::from(frame.width) * u64::from(frame.height),
        all_zero: tally.all_zero,
        color_zero: tally.color_zero,
        only_value: (tally.seen.len() == 1).then(|| tally.seen[0].to_le_bytes()),
        distinct,
        byte_min: tally.byte_min,
        byte_max: tally.byte_max,
        rows_like_first,
    })
}

/// Search a whole frame for a marker, and count what its rows held when no
/// marker was decoded in it.
fn search(frame: &Frame<'_>, last: Option<Place>) -> (Outcome, Option<Result<RowsHeld, String>>) {
    let reading = screen_marker::read(frame, last);
    let held = match reading {
        Reading::Decoded { .. } => None,
        Reading::NotDecodable { .. } | Reading::NotFound => Some(rows_held(frame)),
    };
    (Outcome::Read(reading), held)
}

fn four(bytes: [u8; 4]) -> Native {
    Native::List(bytes.map(|byte| Native::U32(u32::from(byte))).to_vec())
}

/// The record's `rows_held`: Scalars and lists of four, and nothing longer.
fn held_member(held: &Result<RowsHeld, String>) -> Native {
    let held = match held {
        Ok(held) => held,
        Err(why) => return Native::not_read(why.clone()),
    };
    let mut fields = vec![
        ("rows".to_owned(), Native::U32(held.rows)),
        ("pixels".to_owned(), Native::U64(held.pixels)),
        ("all_zero".to_owned(), Native::U64(held.all_zero)),
        ("color_zero".to_owned(), Native::U64(held.color_zero)),
    ];
    if let Some(value) = held.only_value {
        fields.push(("only_value".to_owned(), four(value)));
    }
    fields.push(match held.distinct {
        Distinct::Counted(count) => ("distinct_values".to_owned(), Native::U32(count)),
        Distinct::MoreThan(cap) => ("distinct_values_more_than".to_owned(), Native::U32(cap)),
    });
    fields.extend([
        ("byte_min".to_owned(), four(held.byte_min)),
        ("byte_max".to_owned(), four(held.byte_max)),
        (
            "rows_like_first".to_owned(),
            Native::U32(held.rows_like_first),
        ),
    ]);
    Native::Map(fields)
}

fn place(found: Place) -> Native {
    Native::Map(vec![
        ("x".to_owned(), Native::U32(found.x)),
        ("y".to_owned(), Native::U32(found.y)),
        ("width".to_owned(), Native::U32(found.width)),
        ("height".to_owned(), Native::U32(found.height)),
    ])
}

fn confidence(thousandths: u16) -> Native {
    Native::F64(f64::from(thousandths) / 1000.0)
}

/// One buffer's reading as its record. `batch` is the frame or the buffer it
/// belongs to, and `resource` what that frame or stream is, so that a reader
/// finds the buffer's own record beside it. The record is derived: It is
/// what the instrument made of the pixels, and holds none of them.
pub(crate) fn record(
    mechanism: (&'static str, &'static str),
    looked: &Looked,
    memory: &str,
    batch: u64,
    resource: Option<Resource>,
) -> Record {
    let mut fields: Vec<(String, Native)> = Vec::new();
    let mut put = |key: &str, value: Native| fields.push((key.to_owned(), value));
    match &looked.outcome {
        Outcome::Read(Reading::Decoded {
            counter,
            emitter,
            place: found,
            confidence: sure,
            flipped,
        }) => {
            put("outcome", Native::Str("decoded".to_owned()));
            put("counter", Native::U32(u32::from(*counter)));
            put("emitter", Native::Str(emitter.label().to_owned()));
            put("found_at", place(*found));
            put("confidence", confidence(*sure));
            put(
                "orientation",
                Native::Str(
                    if *flipped {
                        "flipped_vertically"
                    } else {
                        "as_stored"
                    }
                    .to_owned(),
                ),
            );
        }
        Outcome::Read(Reading::NotDecodable {
            place: found,
            confidence: sure,
        }) => {
            put("outcome", Native::Str("not_decodable".to_owned()));
            put("found_at", place(*found));
            put("confidence", confidence(*sure));
            put(
                "reason",
                Native::Str(
                    "a marker's finder rows and rails were found, and the cells between them \
                     carry no valid check value"
                        .to_owned(),
                ),
            );
        }
        Outcome::Read(Reading::NotFound) => {
            put("outcome", Native::Str("not_found".to_owned()));
        }
        Outcome::NotRead(why) => {
            put("outcome", Native::Str("not_read".to_owned()));
            put("reason", Native::Str(why.clone()));
        }
    }
    if let Some(held) = &looked.rows_held {
        put("rows_held", held_member(held));
    }
    put("memory", Native::Str(memory.to_owned()));
    if let Some(path) = looked.read_path {
        put("read_path", Native::Str(path.to_owned()));
    }
    if let Some(stride) = looked.map_stride {
        put("map_stride", Native::U32(stride));
    }
    put(
        "pixel_format",
        looked
            .pixel_format
            .as_ref()
            .map_or(Native::Null, |format| Native::Str(format.clone())),
    );
    put("bytes_copied", Native::U64(looked.bytes_copied));
    let mut record = Record::observed_at(
        mechanism,
        MEMBER,
        Kind::Derived,
        Native::Map(fields),
        looked.ended_ns,
    );
    record.stamps.insert(
        0,
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: looked.started_ns,
            role: "read_started".to_owned(),
        },
    );
    record.batch_ref = Some(batch);
    record.resource = resource;
    record
}

/// The record that says pixel reading was on for a route, written once before
/// its first buffer: What is read, what is kept, and from what memory.
pub(crate) fn statement_record(
    mechanism: (&'static str, &'static str),
    memory: &str,
    arrival_ns: u64,
) -> Record {
    Record::observed_at(
        mechanism,
        STATEMENT,
        Kind::Op {
            initiative: crate::record::Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("on".to_owned(), Native::Bool(true)),
            (
                "looks_for".to_owned(),
                Native::Str("a screen marker in each buffer".to_owned()),
            ),
            (
                "keeps".to_owned(),
                Native::Str(
                    "the counter decoded, the emitter, where the marker was found and a \
                     confidence; for a buffer with no marker decoded, figures of what its rows \
                     held from which no image can be rebuilt; no pixel"
                        .to_owned(),
                ),
            ),
            ("memory".to_owned(), Native::Str(memory.to_owned())),
        ]),
        arrival_ns,
    )
}

/// Why a buffer of this geometry is not read, when it is not.
fn unreadable(geometry: &Geometry) -> Option<String> {
    if PixelLayout::named(&geometry.format).is_none() {
        return Some(format!(
            "the pixel format {} is not one of the four-byte formats the marker reader knows",
            geometry.format
        ));
    }
    (geometry.width == 0 || geometry.height == 0 || geometry.stride < geometry.width * 4).then(
        || {
            format!(
                "a buffer of {} by {} with a stride of {} holds no rows of four-byte pixels",
                geometry.width, geometry.height, geometry.stride
            )
        },
    )
}

/// Reads the buffers of a `wl_shm` pool the instrument made, through the file
/// behind the pool. It remembers where the last buffer had its marker, and
/// copies only those rows of the next one when the marker is still there.
#[derive(Default)]
pub(crate) struct PoolReader {
    bytes: Vec<u8>,
    last: Option<Place>,
}

impl PoolReader {
    /// Look for a marker in the buffer whose pixels `backing` holds.
    pub(crate) fn look(&mut self, backing: &File, geometry: &Geometry) -> Looked {
        let started_ns = timing::monotonic_now_ns();
        let format = Some(geometry.format.as_str());
        let layout = match (unreadable(geometry), PixelLayout::named(&geometry.format)) {
            (None, Some(layout)) => layout,
            (why, _) => {
                let why = why.unwrap_or_else(|| "the buffer's format has no layout".to_owned());
                return Looked::ended(Outcome::NotRead(why), format, 0, started_ns);
            }
        };
        let size = geometry.stride as usize * geometry.height as usize;
        self.bytes.resize(size, 0);
        let mut copied = 0u64;

        // The rows the last marker was in, and nothing else, when it is
        // still there.
        if let Some(found) = self.last {
            let from = (found.y as usize * geometry.stride as usize).min(size);
            let to = ((found.y + found.height) as usize * geometry.stride as usize).min(size);
            if backing
                .read_exact_at(&mut self.bytes[from..to], from as u64)
                .is_ok()
            {
                copied += (to - from) as u64;
                let frame = self.frame(geometry, layout);
                if let Some(reading @ Reading::Decoded { .. }) =
                    screen_marker::read_at(&frame, found)
                {
                    return Looked::ended(Outcome::Read(reading), format, copied, started_ns);
                }
            }
        }
        if let Err(error) = backing.read_exact_at(&mut self.bytes, 0) {
            self.last = None;
            return Looked::ended(
                Outcome::NotRead(format!("reading the file behind the buffer: {error}")),
                format,
                copied,
                started_ns,
            );
        }
        copied += size as u64;
        let (outcome, held) = search(&self.frame(geometry, layout), None);
        let looked = Looked::ended_holding(outcome, held, format, copied, started_ns);
        self.last = looked.decoded_at();
        looked
    }

    fn frame(&self, geometry: &Geometry, layout: PixelLayout) -> Frame<'_> {
        Frame {
            bytes: &self.bytes,
            width: geometry.width,
            height: geometry.height,
            stride: geometry.stride,
            layout,
        }
    }
}

/// Look for a marker in memory that is already mapped: A buffer of a screen
/// cast, as the client library handed it over. `mapped` is nothing when the
/// library mapped nothing, and `why_unmapped` then says why. `offset` is
/// where the chunk says the pixels begin. `last` is where the stream's last
/// buffer had its marker, and is kept up to date.
#[cfg_attr(
    not(any(test, feature = "pipewire", feature = "dmabuf")),
    expect(
        dead_code,
        reason = "the reader of a screen cast's buffers, and of a DMA-BUF that is not read; the \
                  two are in a build only with the pipewire or the dmabuf feature"
    )
)]
pub(crate) fn look_in(
    mapped: Option<&[u8]>,
    why_unmapped: &str,
    offset: usize,
    geometry: Option<&Geometry>,
    last: &mut Option<Place>,
) -> Looked {
    let started_ns = timing::monotonic_now_ns();
    let format = geometry.map(|geometry| geometry.format.as_str());
    let not_read = |why: String| Looked::ended(Outcome::NotRead(why), format, 0, started_ns);
    let Some(mapped) = mapped else {
        return not_read(why_unmapped.to_owned());
    };
    let Some(geometry) = geometry else {
        return not_read(
            "the stream's format was not read, so the buffer's size and pixel layout are not \
             known"
                .to_owned(),
        );
    };
    let layout = match (unreadable(geometry), PixelLayout::named(&geometry.format)) {
        (None, Some(layout)) => layout,
        (why, _) => {
            return not_read(why.unwrap_or_else(|| "the buffer's format has no layout".to_owned()));
        }
    };
    let frame = Frame {
        bytes: mapped.get(offset..).unwrap_or(&[]),
        width: geometry.width,
        height: geometry.height,
        stride: geometry.stride,
        layout,
    };
    if !frame.is_whole() {
        return not_read(format!(
            "the mapped memory is {} bytes from the chunk's offset, fewer than {} by {} pixels at \
             a stride of {} need",
            frame.bytes.len(),
            geometry.width,
            geometry.height,
            geometry.stride
        ));
    }
    let (outcome, held) = search(&frame, *last);
    let looked = Looked::ended_holding(outcome, held, format, 0, started_ns).through(LIBRARY_PATH);
    *last = looked.decoded_at();
    looked
}

/// A reading made in rows that begin at `first_row` of the buffer, with its
/// place as the buffer has it.
fn in_the_buffer(reading: Reading, first_row: u32) -> Reading {
    let down = |place: Place| Place {
        y: place.y + first_row,
        ..place
    };
    match reading {
        Reading::Decoded {
            counter,
            emitter,
            place,
            confidence,
            flipped,
        } => Reading::Decoded {
            counter,
            emitter,
            place: down(place),
            confidence,
            flipped,
        },
        Reading::NotDecodable { place, confidence } => Reading::NotDecodable {
            place: down(place),
            confidence,
        },
        Reading::NotFound => Reading::NotFound,
    }
}

/// Look for a marker in a linear DMA-BUF whose rows the helper crate copies
/// out on request. `copy_rows` hands back the rows asked for, each with its
/// whole stride, which is the buffer's, or why it could not.
#[cfg_attr(
    not(any(test, feature = "pipewire")),
    expect(
        dead_code,
        reason = "the reader of a DMA-BUF through the helper crate, which is in a build only \
                  with the pipewire feature"
    )
)]
pub(crate) fn look_through_rows(
    copy_rows: &mut dyn FnMut(Range<u32>) -> Result<Vec<u8>, String>,
    geometry: Option<&Geometry>,
    last: &mut Option<Place>,
) -> Looked {
    let stride = geometry.map_or(0, |geometry| geometry.stride);
    look_through(
        &mut |rows| copy_rows(rows).map(|bytes| Rows { bytes, stride }),
        geometry,
        last,
        HELPER_PATH,
    )
}

/// Look for a marker in a DMA-BUF the instrument allocated through libgbm,
/// whose rows `map_rows` reads through libgbm's own mapping and copies out,
/// with the stride the mapping gave, or says why it could not. The stride of
/// the last rows read is kept in the reading.
#[cfg_attr(
    not(any(test, feature = "dmabuf")),
    expect(
        dead_code,
        reason = "the reader of a DMA-BUF libgbm allocated, which is in a build only with the \
                  dmabuf feature"
    )
)]
pub(crate) fn look_through_map(
    map_rows: &mut dyn FnMut(Range<u32>) -> Result<Rows, String>,
    geometry: &Geometry,
    last: &mut Option<Place>,
) -> Looked {
    let mut stride = None;
    let mut looked = look_through(
        &mut |rows| {
            let read = map_rows(rows)?;
            stride = Some(read.stride);
            Ok(read)
        },
        Some(geometry),
        last,
        GBM_MAP_PATH,
    );
    looked.map_stride = stride;
    looked
}

/// Look for a marker in a buffer whose rows are copied out on request,
/// through `path`. `copy_rows` hands back the rows asked for with the stride
/// they are laid out at, or why it could not. The rows the last buffer had
/// its marker in are asked for first, and the whole buffer only when the
/// marker is not there any more. `last` is kept up to date. What was copied
/// is searched and dropped here.
#[cfg_attr(
    not(any(test, feature = "pipewire", feature = "dmabuf")),
    expect(
        dead_code,
        reason = "the readers of a DMA-BUF, which are in a build only with the pipewire or the \
                  dmabuf feature"
    )
)]
fn look_through(
    copy_rows: &mut dyn FnMut(Range<u32>) -> Result<Rows, String>,
    geometry: Option<&Geometry>,
    last: &mut Option<Place>,
    path: &'static str,
) -> Looked {
    let started_ns = timing::monotonic_now_ns();
    let format = geometry.map(|geometry| geometry.format.as_str());
    let Some(geometry) = geometry else {
        return Looked::ended(
            Outcome::NotRead(
                "the stream's format was not read, so the buffer's size and pixel layout are not \
                 known"
                    .to_owned(),
            ),
            format,
            0,
            started_ns,
        );
    };
    let layout = match (unreadable(geometry), PixelLayout::named(&geometry.format)) {
        (None, Some(layout)) => layout,
        (why, _) => {
            let why = why.unwrap_or_else(|| "the buffer's format has no layout".to_owned());
            return Looked::ended(Outcome::NotRead(why), format, 0, started_ns);
        }
    };
    let mut copied = 0u64;
    let was_at = last
        .take()
        .filter(|found| found.height > 0 && found.y < geometry.height);
    if let Some(found) = was_at {
        let rows = found.y..found.y.saturating_add(found.height).min(geometry.height);
        match copy_rows(rows.clone()) {
            Ok(read) => {
                copied += read.bytes.len() as u64;
                let frame = Frame {
                    bytes: &read.bytes,
                    width: geometry.width,
                    height: rows.end - rows.start,
                    stride: read.stride,
                    layout,
                };
                let there = screen_marker::read_at(&frame, Place { y: 0, ..found });
                if let Some(reading @ Reading::Decoded { .. }) = there {
                    let looked = Looked::ended(
                        Outcome::Read(in_the_buffer(reading, rows.start)),
                        format,
                        copied,
                        started_ns,
                    )
                    .through(path);
                    *last = looked.decoded_at();
                    return looked;
                }
            }
            Err(why) => {
                return Looked::ended(Outcome::NotRead(why), format, copied, started_ns)
                    .through(path);
            }
        }
    }
    let looked = match copy_rows(0..geometry.height) {
        Ok(read) => {
            copied += read.bytes.len() as u64;
            let frame = Frame {
                bytes: &read.bytes,
                width: geometry.width,
                height: geometry.height,
                stride: read.stride,
                layout,
            };
            let (outcome, held) = search(&frame, None);
            Looked::ended_holding(outcome, held, format, copied, started_ns)
        }
        Err(why) => Looked::ended(Outcome::NotRead(why), format, copied, started_ns),
    }
    .through(path);
    *last = looked.decoded_at();
    looked
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::record::Phase;
    use crate::screen_marker::Emitter;

    const WLR: (&str, &str) = ("wlr-screencopy", "capture.wlr_screencopy");

    fn geometry(format: &str) -> Geometry {
        Geometry {
            width: 400,
            height: 300,
            stride: 1600,
            format: format.to_owned(),
        }
    }

    /// The bytes of a buffer of [`geometry`] with a marker at `origin`, or
    /// with none.
    fn pixels(marker: Option<(u16, (u32, u32))>) -> Vec<u8> {
        let mut bytes = vec![0x40u8; 1600 * 300];
        if let Some((counter, (left, top))) = marker {
            let grid = screen_marker::cells(counter, Emitter::Animation);
            for (cell_row, cells) in grid.iter().enumerate() {
                let row = screen_marker::pixel_row(cells, 12);
                for line in 0..12 {
                    let at = ((top as usize + cell_row * 12 + line) * 1600) + left as usize * 4;
                    bytes[at..at + row.len()].copy_from_slice(&row);
                }
            }
        }
        bytes
    }

    fn file_of(bytes: &[u8]) -> File {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        file
    }

    fn counter_of(looked: &Looked) -> Option<u16> {
        match looked.outcome {
            Outcome::Read(Reading::Decoded { counter, .. }) => Some(counter),
            _ => None,
        }
    }

    #[test]
    fn a_pool_is_read_through_its_file_and_only_the_markers_rows_the_second_time() {
        let mut reader = PoolReader::default();
        let first = reader.look(
            &file_of(&pixels(Some((41, (20, 30))))),
            &geometry("Xrgb8888"),
        );
        assert_eq!(counter_of(&first), Some(41));
        assert_eq!(first.bytes_copied, 1600 * 300);
        assert_eq!(first.pixel_format.as_deref(), Some("Xrgb8888"));
        assert!(first.ended_ns >= first.started_ns);

        // The marker has not moved: The rows it is in are all that is copied.
        let second = reader.look(
            &file_of(&pixels(Some((42, (20, 30))))),
            &geometry("Xrgb8888"),
        );
        assert_eq!(counter_of(&second), Some(42));
        assert_eq!(second.bytes_copied, 1600 * 84);

        // It moved: Its old rows are copied, then the whole buffer.
        let moved = reader.look(
            &file_of(&pixels(Some((43, (200, 150))))),
            &geometry("Xrgb8888"),
        );
        assert_eq!(counter_of(&moved), Some(43));
        assert_eq!(moved.bytes_copied, 1600 * 84 + 1600 * 300);

        // It is gone: The buffer is searched and nothing is remembered.
        let gone = reader.look(&file_of(&pixels(None)), &geometry("Xrgb8888"));
        assert_eq!(gone.outcome, Outcome::Read(Reading::NotFound));
        assert_eq!(reader.last, None);
    }

    #[test]
    fn a_format_the_reader_does_not_know_or_a_file_too_short_is_not_read_and_says_why() {
        let mut reader = PoolReader::default();
        let odd = reader.look(&file_of(&pixels(None)), &geometry("Xrgb2101010"));
        let Outcome::NotRead(why) = &odd.outcome else {
            panic!("a ten-bit format is not read as an eight-bit one");
        };
        assert!(why.contains("Xrgb2101010"), "{why}");
        assert_eq!(odd.bytes_copied, 0);

        let short = reader.look(&file_of(&[0u8; 64]), &geometry("Xrgb8888"));
        assert!(
            matches!(&short.outcome, Outcome::NotRead(why) if why.contains("reading the file"))
        );

        let bent = Geometry {
            stride: 100,
            ..geometry("Xrgb8888")
        };
        assert!(matches!(
            reader.look(&file_of(&pixels(None)), &bent).outcome,
            Outcome::NotRead(_)
        ));
    }

    #[test]
    fn mapped_memory_is_read_in_place_from_the_chunks_offset() {
        let mut bytes = vec![0u8; 64];
        bytes.extend(pixels(Some((7, (40, 40)))));
        let mut last = None;
        let looked = look_in(Some(&bytes), "", 64, Some(&geometry("BGRx")), &mut last);
        assert_eq!(counter_of(&looked), Some(7));
        assert_eq!(looked.bytes_copied, 0);
        assert!(last.is_some());
        assert_eq!(looked.read_path, Some(LIBRARY_PATH));

        // The same bytes named as red first show the same marker: Its cells
        // are black and white in every layout.
        let other = look_in(Some(&bytes), "", 64, Some(&geometry("RGBA")), &mut None);
        assert_eq!(counter_of(&other), Some(7));
    }

    #[test]
    fn memory_that_was_not_mapped_is_not_read_and_the_reason_is_kept() {
        let mut last = Some(Place {
            x: 1,
            y: 1,
            width: 7,
            height: 7,
        });
        let unmapped = look_in(
            None,
            DMA_BUF_NOT_MAPPABLE,
            0,
            Some(&geometry("BGRx")),
            &mut last,
        );
        assert_eq!(
            unmapped.outcome,
            Outcome::NotRead(DMA_BUF_NOT_MAPPABLE.to_owned())
        );
        assert!(DMA_BUF_NOT_MAPPABLE.starts_with("DMA-BUF not mappable"));

        let no_format = look_in(Some(&[0u8; 16]), "", 0, None, &mut None);
        assert!(matches!(&no_format.outcome, Outcome::NotRead(why) if why.contains("format")));
        assert_eq!(no_format.pixel_format, None);

        // A DMA-BUF whose size the library gives as nothing is mapped to
        // nothing, and no byte past it is touched.
        let empty = look_in(Some(&[]), "", 0, Some(&geometry("BGRx")), &mut None);
        assert!(matches!(&empty.outcome, Outcome::NotRead(why) if why.contains("0 bytes")));
        let past = look_in(Some(&[0u8; 8]), "", 100, Some(&geometry("BGRx")), &mut None);
        assert!(matches!(past.outcome, Outcome::NotRead(_)));
    }

    /// What the helper crate does for a DMA-BUF, done over bytes in memory:
    /// The rows asked for, each with its whole stride, and a note of each
    /// request as its first row and the one past its last.
    fn rows_of<'a>(
        bytes: &'a [u8],
        asked: &'a std::cell::RefCell<Vec<(u32, u32)>>,
    ) -> impl FnMut(Range<u32>) -> Result<Vec<u8>, String> + 'a {
        move |rows| {
            asked.borrow_mut().push((rows.start, rows.end));
            Ok(bytes[rows.start as usize * 1600..rows.end as usize * 1600].to_vec())
        }
    }

    #[test]
    fn a_buffer_read_by_rows_is_copied_whole_once_and_then_only_where_the_marker_was() {
        let asked = std::cell::RefCell::new(Vec::new());
        let mut last = None;
        let first_bytes = pixels(Some((41, (20, 30))));
        let first = look_through_rows(
            &mut rows_of(&first_bytes, &asked),
            Some(&geometry("BGRx")),
            &mut last,
        );
        assert_eq!(counter_of(&first), Some(41));
        assert_eq!(first.bytes_copied, 1600 * 300);
        assert_eq!(first.read_path, Some(HELPER_PATH));
        assert_eq!(*asked.borrow(), [(0, 300)]);
        let found = last.unwrap();
        assert_eq!((found.x, found.y, found.height), (32, 42, 84));

        // The marker has not moved: Its rows alone are asked for, and the
        // place read in them is given as the buffer has it.
        asked.borrow_mut().clear();
        let second_bytes = pixels(Some((42, (20, 30))));
        let second = look_through_rows(
            &mut rows_of(&second_bytes, &asked),
            Some(&geometry("BGRx")),
            &mut last,
        );
        assert_eq!(counter_of(&second), Some(42));
        assert_eq!(second.bytes_copied, 1600 * 84);
        assert_eq!(*asked.borrow(), [(42, 126)]);
        assert_eq!(last, Some(found));
        assert_eq!(second.decoded_at(), Some(found));

        // It moved: Its old rows, then the whole buffer.
        asked.borrow_mut().clear();
        let moved_bytes = pixels(Some((43, (200, 150))));
        let moved = look_through_rows(
            &mut rows_of(&moved_bytes, &asked),
            Some(&geometry("BGRx")),
            &mut last,
        );
        assert_eq!(counter_of(&moved), Some(43));
        assert_eq!(moved.bytes_copied, 1600 * 84 + 1600 * 300);
        assert_eq!(*asked.borrow(), [(42, 126), (0, 300)]);
        assert_eq!(last.map(|place| place.y), Some(162));

        // It is gone: Searched, nothing found, nothing remembered.
        let none = pixels(None);
        let gone = look_through_rows(
            &mut rows_of(&none, &asked),
            Some(&geometry("BGRx")),
            &mut last,
        );
        assert_eq!(gone.outcome, Outcome::Read(Reading::NotFound));
        assert_eq!(gone.read_path, Some(HELPER_PATH));
        assert_eq!(last, None);
    }

    #[test]
    fn rows_that_could_not_be_copied_are_a_buffer_not_read_with_the_refusal_as_its_reason() {
        let refusal = "mmap of the DMA-BUF, read-only and shared, was refused: Permission denied";
        let mut refuse = |_: Range<u32>| Err(refusal.to_owned());
        let mut last = Some(Place {
            x: 32,
            y: 42,
            width: 84,
            height: 84,
        });
        let unread = look_through_rows(&mut refuse, Some(&geometry("BGRx")), &mut last);
        assert_eq!(unread.outcome, Outcome::NotRead(refusal.to_owned()));
        assert_eq!(unread.bytes_copied, 0);
        // The path that was tried is named, and nothing is remembered.
        assert_eq!(unread.read_path, Some(HELPER_PATH));
        assert_eq!(last, None);
        let read = record(WLR, &unread, "DmaBuf", 0, None);
        assert_eq!(
            read.field("read_path").and_then(Native::as_str),
            Some("helper mmap, read-only, synced")
        );
        assert_eq!(read.field("reason").and_then(Native::as_str), Some(refusal));

        // With no format, or one the reader does not know, no row is asked
        // for and no path was tried.
        let mut never = |_: Range<u32>| -> Result<Vec<u8>, String> {
            panic!("no row is copied of a buffer that cannot be read")
        };
        let no_format = look_through_rows(&mut never, None, &mut None);
        assert!(matches!(&no_format.outcome, Outcome::NotRead(why) if why.contains("format")));
        assert_eq!(no_format.read_path, None);
        let odd = look_through_rows(&mut never, Some(&geometry("xRGB_210LE")), &mut None);
        assert!(matches!(&odd.outcome, Outcome::NotRead(why) if why.contains("xRGB_210LE")));
        // A place remembered from a larger format is not asked for past the
        // buffer's last row.
        let asked = std::cell::RefCell::new(Vec::new());
        let bytes = pixels(None);
        let mut beyond = Some(Place {
            x: 0,
            y: 290,
            width: 84,
            height: 84,
        });
        look_through_rows(
            &mut rows_of(&bytes, &asked),
            Some(&geometry("BGRx")),
            &mut beyond,
        );
        assert_eq!(*asked.borrow(), [(290, 300), (0, 300)]);
        let mut outside = Some(Place {
            x: 0,
            y: 300,
            width: 84,
            height: 84,
        });
        asked.borrow_mut().clear();
        look_through_rows(
            &mut rows_of(&bytes, &asked),
            Some(&geometry("BGRx")),
            &mut outside,
        );
        assert_eq!(*asked.borrow(), [(0, 300)]);
    }

    /// Rows of [`pixels`] as a mapping lays them out at `stride`, which may
    /// be wider than the buffer's own, with the rows asked for noted.
    fn mapped_at<'a>(
        bytes: &'a [u8],
        stride: u32,
        asked: &'a std::cell::RefCell<Vec<(u32, u32)>>,
    ) -> impl FnMut(Range<u32>) -> Result<Rows, String> + 'a {
        move |rows: Range<u32>| {
            asked.borrow_mut().push((rows.start, rows.end));
            let mut laid = Vec::new();
            for row in rows {
                let at = row as usize * 1600;
                laid.extend_from_slice(&bytes[at..at + 1600]);
                laid.resize(laid.len() + (stride as usize - 1600), 0xEE);
            }
            Ok(Rows {
                bytes: laid,
                stride,
            })
        }
    }

    #[test]
    fn a_buffer_libgbm_maps_is_read_at_the_stride_of_the_mapping_and_says_so() {
        let asked = std::cell::RefCell::new(Vec::new());
        let mut last = None;
        let bytes = pixels(Some((41, (20, 30))));
        // The mapping's rows are wider than the buffer's: A staging copy of
        // a tiled buffer, or one of a driver's own alignment.
        let first = look_through_map(
            &mut mapped_at(&bytes, 1664, &asked),
            &geometry("Xrgb8888"),
            &mut last,
        );
        assert_eq!(counter_of(&first), Some(41));
        assert_eq!(first.read_path, Some(GBM_MAP_PATH));
        assert_eq!(first.map_stride, Some(1664));
        assert_eq!(first.bytes_copied, 1664 * 300);
        assert_eq!(*asked.borrow(), [(0, 300)]);
        let found = last.unwrap();
        // The next buffer's marker is read from its rows alone, again at the
        // mapping's stride.
        asked.borrow_mut().clear();
        let next = pixels(Some((42, (20, 30))));
        let second = look_through_map(
            &mut mapped_at(&next, 1664, &asked),
            &geometry("Xrgb8888"),
            &mut last,
        );
        assert_eq!(counter_of(&second), Some(42));
        assert_eq!(*asked.borrow(), [(found.y, found.y + found.height)]);
        assert_eq!(second.map_stride, Some(1664));

        let read = record(WLR, &second, "DmaBuf", 1, None);
        assert_eq!(
            read.field("read_path").and_then(Native::as_str),
            Some("libgbm map (gbm_bo_map), read-only")
        );
        assert!(matches!(read.field("map_stride"), Some(Native::U32(1664))));
        // The helper's readings name no stride of a mapping.
        let helped = look_through_rows(
            &mut rows_of(&bytes, &asked),
            Some(&geometry("Xrgb8888")),
            &mut None,
        );
        assert_eq!(helped.map_stride, None);
        assert!(
            record(WLR, &helped, "DmaBuf", 1, None)
                .field("map_stride")
                .is_none()
        );
    }

    #[test]
    fn a_mapping_libgbm_refused_is_a_buffer_not_read_with_the_path_and_no_stride() {
        let refusal = "libgbm did not map rows 0 to 300 of the buffer for reading (gbm_bo_map): \
                       Invalid argument (os error 22)";
        let mut refuse = |_: Range<u32>| -> Result<Rows, String> { Err(refusal.to_owned()) };
        let mut last = None;
        let unread = look_through_map(&mut refuse, &geometry("Xrgb8888"), &mut last);
        assert_eq!(unread.outcome, Outcome::NotRead(refusal.to_owned()));
        assert_eq!(unread.read_path, Some(GBM_MAP_PATH));
        assert_eq!(unread.map_stride, None);
        assert_eq!(unread.bytes_copied, 0);
        let read = record(WLR, &unread, "DmaBuf", 0, None);
        assert_eq!(
            read.field("outcome").and_then(Native::as_str),
            Some("not_read")
        );
        assert_eq!(read.field("reason").and_then(Native::as_str), Some(refusal));
        assert_eq!(
            read.field("read_path").and_then(Native::as_str),
            Some(GBM_MAP_PATH)
        );
    }

    #[test]
    fn a_buffer_libgbm_allocated_is_read_through_its_mapping_whatever_its_modifier() {
        // The choice takes no layout: libgbm's mapping is linear rows of a
        // buffer of any modifier. Only --no-dmabuf-map turns it off.
        assert_eq!(through_gbm_map(true), Ok(()));
        let off = through_gbm_map(false).unwrap_err();
        assert!(off.starts_with("--no-dmabuf-map: "), "{off}");
        assert!(off.contains("libgbm"), "{off}");
        assert_ne!(GBM_MAP_PATH, HELPER_PATH);
    }

    #[test]
    fn a_reading_is_a_derived_record_in_its_frames_batch_that_holds_no_pixel() {
        let frame = Some(Resource {
            kind: "frame".to_owned(),
            id: 3,
            phase: Phase::Updated,
        });
        let mut reader = PoolReader::default();
        let looked = reader.look(
            &file_of(&pixels(Some((300, (20, 30))))),
            &geometry("Xrgb8888"),
        );
        let read = record(WLR, &looked, OWN_POOL, 3, frame.clone());
        assert_eq!(read.member, "marker_read");
        assert!(matches!(read.kind, Kind::Derived));
        assert_eq!(read.batch_ref, Some(3));
        assert_eq!(read.resource.as_ref().map(|r| r.id), Some(3));
        assert_eq!(
            read.field("outcome").and_then(Native::as_str),
            Some("decoded")
        );
        assert_eq!(read.field("counter").and_then(Native::as_u64), Some(300));
        assert_eq!(
            read.field("emitter").and_then(Native::as_str),
            Some("animation")
        );
        // The block starts one cell of twelve pixels in from the quiet zone.
        let found = read.field("found_at").unwrap();
        assert_eq!(found.get("x").and_then(Native::as_u64), Some(32));
        assert_eq!(found.get("y").and_then(Native::as_u64), Some(42));
        assert_eq!(found.get("width").and_then(Native::as_u64), Some(84));
        assert!(
            matches!(read.field("confidence"), Some(Native::F64(sure)) if (*sure - 1.0).abs() < 1e-9)
        );
        assert_eq!(
            read.field("orientation").and_then(Native::as_str),
            Some("as_stored")
        );
        assert_eq!(
            read.field("memory").and_then(Native::as_str),
            Some(OWN_POOL)
        );
        assert_eq!(
            read.field("bytes_copied").and_then(Native::as_u64),
            Some(480_000)
        );
        assert_eq!(
            read.stamp("read_started").unwrap().value_ns,
            looked.started_ns
        );
        assert_eq!(read.stamp("observed").unwrap().value_ns, looked.ended_ns);
        // Nothing in the record is as large as a row of pixels.
        assert!(serde_json::to_string(&read).unwrap().len() < 1_200);

        let unread = Looked {
            outcome: Outcome::NotRead(DMA_BUF_NOT_MAPPABLE.to_owned()),
            pixel_format: None,
            bytes_copied: 0,
            started_ns: 10,
            ended_ns: 12,
            read_path: None,
            map_stride: None,
            rows_held: None,
        };
        let read = record(WLR, &unread, "DmaBuf", 0, None);
        // A reading through no named path has no path in its record.
        assert!(read.field("read_path").is_none());
        assert_eq!(
            read.field("outcome").and_then(Native::as_str),
            Some("not_read")
        );
        assert!(
            read.field("reason")
                .and_then(Native::as_str)
                .unwrap()
                .starts_with("DMA-BUF")
        );
        assert!(matches!(read.field("pixel_format"), Some(Native::Null)));
        assert!(read.field("counter").is_none());

        let none = Looked {
            outcome: Outcome::Read(Reading::NotFound),
            ..unread.clone()
        };
        let read = record(WLR, &none, OWN_POOL, 0, None);
        assert_eq!(
            read.field("outcome").and_then(Native::as_str),
            Some("not_found")
        );
        assert!(read.field("found_at").is_none());
    }

    /// A frame of `width` by `rows.len()` pixels laid at `stride`, each row
    /// the pixels given and the bytes past them `0xEE`.
    fn laid(rows: &[Vec<[u8; 4]>], stride: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        for row in rows {
            let start = bytes.len();
            bytes.extend(row.iter().flatten());
            bytes.resize(start + stride, 0xEE);
        }
        bytes
    }

    fn held_over(bytes: &[u8], width: u32, height: u32, stride: u32) -> Result<RowsHeld, String> {
        rows_held(&Frame {
            bytes,
            width,
            height,
            stride,
            layout: PixelLayout::BLUE_FIRST,
        })
    }

    #[test]
    fn rows_of_zero_bytes_are_counted_as_zero_one_value_and_every_row_the_first() {
        let held = held_over(&[0u8; 4 * 3 * 4], 4, 3, 16).unwrap();
        assert_eq!(
            held,
            RowsHeld {
                rows: 3,
                pixels: 12,
                all_zero: 12,
                color_zero: 12,
                only_value: Some([0; 4]),
                distinct: Distinct::Counted(1),
                byte_min: [0; 4],
                byte_max: [0; 4],
                rows_like_first: 3,
            }
        );
    }

    #[test]
    fn one_color_is_one_value_in_the_order_of_memory_with_no_pixel_zero() {
        let color = [0x10, 0x20, 0x30, 0xFF];
        let bytes = laid(&vec![vec![color; 5]; 4], 24);
        let held = held_over(&bytes, 5, 4, 24).unwrap();
        assert_eq!(held.only_value, Some(color));
        assert_eq!(held.distinct, Distinct::Counted(1));
        assert_eq!((held.all_zero, held.color_zero), (0, 0));
        assert_eq!((held.byte_min, held.byte_max), (color, color));
        assert_eq!(held.rows_like_first, 4);
    }

    #[test]
    fn colors_that_are_zero_are_counted_apart_from_the_fourth_byte() {
        // Opaque black beside pixels of no byte at all, on either layout:
        // The fourth byte is the one no color names.
        let row = vec![[0, 0, 0, 0xFF], [0, 0, 0, 0], [0, 0, 0, 0xFF], [0, 0, 0, 0]];
        let bytes = laid(&[row.clone(), row], 16);
        for layout in [PixelLayout::BLUE_FIRST, PixelLayout::RED_FIRST] {
            let held = rows_held(&Frame {
                bytes: &bytes,
                width: 4,
                height: 2,
                stride: 16,
                layout,
            })
            .unwrap();
            assert_eq!((held.all_zero, held.color_zero), (4, 8));
            assert_eq!(held.only_value, None);
            assert_eq!(held.distinct, Distinct::Counted(2));
            assert_eq!(held.byte_max, [0, 0, 0, 0xFF]);
        }
        // A pixel whose first byte is set is not black: That byte is a color.
        let held = held_over(&laid(&[vec![[0xFF, 0, 0, 0]]], 4), 1, 1, 4).unwrap();
        assert_eq!(held.color_zero, 0);
    }

    #[test]
    fn a_marked_frame_is_counted_as_few_values_with_the_markers_rows_unlike_the_first() {
        let bytes = pixels(Some((41, (20, 30))));
        let held = held_over(&bytes, 400, 300, 1600).unwrap();
        // The background, and the black and the white of the cells.
        assert_eq!(held.distinct, Distinct::Counted(3));
        assert_eq!(held.only_value, None);
        assert_eq!(held.byte_min, [0; 4]);
        assert_eq!(held.byte_max, [0xFF, 0xFF, 0xFF, 0x40]);
        // The marker is 9 cells of 12 rows from row 30; every other row is
        // the background's.
        assert_eq!(held.rows_like_first, 300 - 108);
        assert_eq!(held.pixels, 120_000);
        assert!(held.all_zero > 0 && held.all_zero == held.color_zero);
    }

    #[test]
    fn distinct_values_are_counted_to_the_cap_and_past_it_stated_as_more() {
        let values = |count: u32| -> Vec<[u8; 4]> { (0..count).map(u32::to_le_bytes).collect() };
        let at_cap = laid(&[values(DISTINCT_COUNTED_TO)], 4 * 256);
        let held = held_over(&at_cap, 256, 1, 4 * 256).unwrap();
        assert_eq!(held.distinct, Distinct::Counted(256));
        assert_eq!(held.byte_max, [0xFF, 0, 0, 0]);

        let over = laid(&[values(300), values(300)], 4 * 300);
        let held = held_over(&over, 300, 2, 4 * 300).unwrap();
        assert_eq!(held.distinct, Distinct::MoreThan(256));
        assert_eq!(held.only_value, None);
        // The bounds and the zeros go on being counted past the cap.
        assert_eq!(held.byte_max, [0xFF, 0x01, 0, 0]);
        assert_eq!(held.all_zero, 2);
        assert_eq!(held.rows_like_first, 2);
    }

    #[test]
    fn rows_alike_are_compared_on_their_pixels_and_not_the_bytes_past_them() {
        let (a, b) = ([1, 2, 3, 4], [5, 6, 7, 8]);
        let rows = [vec![a, b], vec![a, b], vec![b, a], vec![a, b]];
        let mut bytes = laid(&rows, 12);
        // What a stride holds past the pixels differs from row to row.
        bytes[8] = 0x01;
        bytes[20] = 0x02;
        let held = held_over(&bytes, 2, 4, 12).unwrap();
        assert_eq!(held.rows_like_first, 3);
        assert_eq!(held.distinct, Distinct::Counted(2));
        assert_eq!((held.byte_min, held.byte_max), (a, b));
    }

    #[test]
    fn rows_fewer_than_the_geometry_needs_are_not_counted_and_say_why() {
        let why = held_over(&[0u8; 40], 4, 3, 16).unwrap_err();
        assert!(why.contains("40 bytes"), "{why}");
        // And the reading records that in the place of the figures.
        let mut rows = |_: Range<u32>| Ok::<_, String>(vec![0u8; 64]);
        let looked = look_through_rows(&mut rows, Some(&geometry("BGRx")), &mut None);
        assert_eq!(looked.outcome, Outcome::Read(Reading::NotFound));
        let read = record(WLR, &looked, "DmaBuf", 0, None);
        assert!(
            read.field("rows_held")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.starts_with("the rows in hand are 64 bytes"))
        );
    }

    /// Every value in `native` is a scalar, or a list of four scalars at
    /// most: Nothing in it could hold a row of pixels.
    fn holds_no_array(native: &Native) -> bool {
        match native {
            Native::List(items) => {
                items.len() <= 4
                    && items.iter().all(|item| {
                        !matches!(item, Native::List(_) | Native::Map(_) | Native::Bytes(_))
                    })
            }
            Native::Map(fields) => fields.iter().all(|(_, value)| holds_no_array(value)),
            Native::Bytes(_) | Native::OpaqueRes { .. } => false,
            _ => true,
        }
    }

    #[test]
    fn every_route_records_what_the_rows_held_when_no_marker_was_decoded_and_only_then() {
        let blank = pixels(None);
        let marked = pixels(Some((5, (20, 30))));
        let asked = std::cell::RefCell::new(Vec::new());
        let mut readings = vec![
            PoolReader::default().look(&file_of(&blank), &geometry("Xrgb8888")),
            look_in(Some(&blank), "", 0, Some(&geometry("BGRx")), &mut None),
            look_through_rows(
                &mut rows_of(&blank, &asked),
                Some(&geometry("BGRx")),
                &mut None,
            ),
            look_through_map(
                &mut mapped_at(&blank, 1664, &asked),
                &geometry("Xrgb8888"),
                &mut None,
            ),
        ];
        for looked in &readings {
            let held = looked.rows_held.as_ref().unwrap().as_ref().unwrap();
            assert_eq!(held.only_value, Some([0x40; 4]));
            assert_eq!((held.rows, held.pixels), (300, 120_000));
        }
        // Decoded, or not read: Nothing is counted.
        let decoded = PoolReader::default().look(&file_of(&marked), &geometry("Xrgb8888"));
        assert_eq!(counter_of(&decoded), Some(5));
        assert_eq!(decoded.rows_held, None);
        let unread = look_in(
            None,
            DMA_BUF_NOT_MAPPABLE,
            0,
            Some(&geometry("BGRx")),
            &mut None,
        );
        assert_eq!(unread.rows_held, None);
        assert!(
            record(WLR, &decoded, OWN_POOL, 0, None)
                .field("rows_held")
                .is_none()
        );

        let read = record(WLR, &readings.remove(0), OWN_POOL, 0, None);
        let held = read.field("rows_held").unwrap();
        let Native::Map(fields) = held else {
            panic!("rows_held is a map");
        };
        let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "rows",
                "pixels",
                "all_zero",
                "color_zero",
                "only_value",
                "distinct_values",
                "byte_min",
                "byte_max",
                "rows_like_first"
            ]
        );
        assert!(holds_no_array(held));
        assert_eq!(
            held.get("distinct_values").and_then(Native::as_u64),
            Some(1)
        );
        assert!(matches!(held.get("only_value"), Some(Native::List(four)) if four.len() == 4));
        // Past the cap the count is a member of its own, and no value is
        // named.
        let many: Vec<u8> = (0..400u32 * 300).flat_map(u32::to_le_bytes).collect();
        let busy = PoolReader::default().look(&file_of(&many), &geometry("Xrgb8888"));
        let read = record(WLR, &busy, OWN_POOL, 0, None);
        let held = read.field("rows_held").unwrap();
        assert!(held.get("distinct_values").is_none());
        assert!(held.get("only_value").is_none());
        assert_eq!(
            held.get("distinct_values_more_than")
                .and_then(Native::as_u64),
            Some(256)
        );
        assert!(holds_no_array(held));
        assert!(serde_json::to_string(&read).unwrap().len() < 1_400);
    }

    #[test]
    fn only_a_linear_dmabuf_is_read_through_the_helper_and_only_while_it_is_allowed() {
        assert_eq!(through_helper(&Layout::Linear, true), Ok(()));
        let off = through_helper(&Layout::Linear, false).unwrap_err();
        assert!(off.starts_with("--no-dmabuf-map"), "{off}");
        let implicit = through_helper(&Layout::NotNamed, true).unwrap_err();
        assert!(implicit.contains("the driver's own"), "{implicit}");
        let tiled = through_helper(&Layout::Other(0x0100_0000_0000_0009), true).unwrap_err();
        assert!(tiled.contains("is not linear"), "{tiled}");
        assert!(through_helper(&Layout::Open(vec![0, 9]), true).is_err());
    }

    #[test]
    fn the_statement_says_what_is_read_and_that_no_pixel_is_kept() {
        let said = statement_record(WLR, OWN_POOL, 77);
        assert_eq!(said.member, "pixel_reading");
        assert!(matches!(said.field("on"), Some(Native::Bool(true))));
        assert!(
            said.field("keeps")
                .and_then(Native::as_str)
                .unwrap()
                .ends_with("no pixel")
        );
        assert_eq!(said.instrument_arrival_ns, 77);
    }
}
