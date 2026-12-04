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
    /// The path a screen cast's buffer was read through, or was tried
    /// through and refused. Nothing where no path was tried, and for the
    /// Wayland routes, which have one.
    pub read_path: Option<&'static str>,
}

impl Looked {
    fn ended(outcome: Outcome, format: Option<&str>, bytes_copied: u64, started_ns: u64) -> Self {
        Self {
            outcome,
            pixel_format: format.map(str::to_owned),
            bytes_copied,
            started_ns,
            ended_ns: timing::monotonic_now_ns(),
            read_path: None,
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
    put("memory", Native::Str(memory.to_owned()));
    if let Some(path) = looked.read_path {
        put("read_path", Native::Str(path.to_owned()));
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
                     confidence; no pixel"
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
        let reading = screen_marker::read(&self.frame(geometry, layout), None);
        let looked = Looked::ended(Outcome::Read(reading), format, copied, started_ns);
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
    not(any(test, feature = "pipewire")),
    expect(
        dead_code,
        reason = "the reader of a screen cast's buffers; the client that hands them over links \
                  libpipewire and is in a build only with the pipewire feature"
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
    let reading = screen_marker::read(&frame, *last);
    let looked = Looked::ended(Outcome::Read(reading), format, 0, started_ns).through(LIBRARY_PATH);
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

/// Look for a marker in a buffer whose rows are copied out on request: A
/// linear DMA-BUF read through the helper crate. `copy_rows` hands back the
/// rows asked for, each with its whole stride, or why it could not. The rows
/// the stream's last buffer had its marker in are asked for first, and the
/// whole buffer only when the marker is not there any more. `last` is kept
/// up to date. What was copied is searched and dropped here.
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
            Ok(bytes) => {
                copied += bytes.len() as u64;
                let frame = Frame {
                    bytes: &bytes,
                    width: geometry.width,
                    height: rows.end - rows.start,
                    stride: geometry.stride,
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
                    .through(HELPER_PATH);
                    *last = looked.decoded_at();
                    return looked;
                }
            }
            Err(why) => {
                return Looked::ended(Outcome::NotRead(why), format, copied, started_ns)
                    .through(HELPER_PATH);
            }
        }
    }
    let looked = match copy_rows(0..geometry.height) {
        Ok(bytes) => {
            copied += bytes.len() as u64;
            let frame = Frame {
                bytes: &bytes,
                width: geometry.width,
                height: geometry.height,
                stride: geometry.stride,
                layout,
            };
            let reading = screen_marker::read(&frame, None);
            Looked::ended(Outcome::Read(reading), format, copied, started_ns)
        }
        Err(why) => Looked::ended(Outcome::NotRead(why), format, copied, started_ns),
    }
    .through(HELPER_PATH);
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
