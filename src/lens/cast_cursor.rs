//! What a screen cast's buffers say of the cursor.
//!
//! A portal session asked for the cursor as metadata gets it beside the
//! frames: Each buffer may carry a cursor metadata block with the cursor's
//! position and hotspot, and, when the producer sends the image, a bitmap.
//! The `portal-screencast` dissector records the block of every buffer as it
//! came, and of a bitmap's image only its length and its SHA-256. This reads
//! those records and counts: How many buffers carried the block, how often
//! the position changed from one buffer to the next, how often the image
//! did, and how the changes are spread in time.
//!
//! Three things are kept apart, because SPA keeps them apart. A buffer with
//! no cursor block says nothing of the cursor. A block whose `id` is 0 is
//! SPA's "no cursor information here". And a block with an `id` has a
//! position, with or without a bitmap.
//!
//! Every figure is on the instrument's clock: The times are the arrivals of
//! the buffers that carried a change, which is when the instrument learned
//! of it and not when the cursor moved. With an injection capture of the
//! same machine and boot, [`series_with_injection`] sets a pointer motion
//! the driver requested against the first buffer after it whose position
//! differs, which is the nearest this toolkit comes to how long a moved
//! cursor takes to reach a consumer of the stream.

use std::collections::BTreeSet;

use serde::Serialize;

use super::cast_timing::{self, MECHANISM_ID};
use super::intervals::{self, IntervalSeries};
use crate::record::{Native, Record};
use crate::timing::{Distribution, MeasuredDuration, Stamp};

/// The names of the figures, as `dsitell timing` lists them.
pub(crate) const POSITION_INTERVAL: &str = "portal_screencast.cursor.position_interval";
pub(crate) const IMAGE_INTERVAL: &str = "portal_screencast.cursor.image_interval";
pub(crate) const POSITION_TO_FRAME: &str = "portal_screencast.cursor.position_to_frame";
pub(crate) const MOTION_TO_POSITION: &str = "portal_screencast.cursor.motion_to_position";
pub(crate) const ESTIMATED_POSITION_RATE: &str = "portal_screencast.cursor.estimated_position_rate";

const ABOUT_POSITION_INTERVAL: &str = "between successive buffers of the screen cast whose cursor \
                                       position differs from the buffer before";
const ABOUT_IMAGE_INTERVAL: &str = "between successive buffers of the screen cast that carried a \
                                    cursor image other than the one before";
const ABOUT_POSITION_TO_FRAME: &str = "from a buffer that carried a new cursor position and no \
                                       frame to the next buffer that carried a frame; as long as \
                                       the screen stays unchanged, and no latency";
const ABOUT_MOTION_TO_POSITION: &str = "from a pointer motion being requested to the first buffer \
                                        of the screen cast after it whose cursor position \
                                        differs; a motion no such buffer followed before the \
                                        next motion was requested has no length";

/// What the estimated rate of position updates is and is not.
pub(crate) const ABOUT_POSITION_RATE: &str = "how often a buffer brought a new cursor position while the pointer moved; it follows the \
     pointer's own motion and the stream's buffers, and is no rate of the display";

/// The portal's name for the cursor mode in which the cursor is metadata.
const AS_METADATA: &str = "metadata";

/// A cursor image as a capture holds it: Its size, its hotspot and its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Image {
    width: u64,
    height: u64,
    hotspot: (i64, i64),
    /// Nothing where the image was not hashed.
    sha256: Option<String>,
}

/// One buffer, as far as the cursor goes.
struct Carried<'a> {
    index: usize,
    arrival: &'a Stamp,
    /// The buffer has a cursor metadata block.
    block: bool,
    /// The block names a cursor (`id` is not 0), at this position.
    position: Option<(i64, i64)>,
    image: Option<Image>,
    /// The buffer's first chunk holds bytes: A frame came with it.
    frame: bool,
}

fn whole(value: Option<&Native>) -> Option<i64> {
    match value? {
        Native::I32(n) => Some(i64::from(*n)),
        Native::I64(n) => Some(*n),
        other => other.as_u64().and_then(|n| i64::try_from(n).ok()),
    }
}

fn point(value: Option<&Native>) -> Option<(i64, i64)> {
    let value = value?;
    Some((whole(value.get("x"))?, whole(value.get("y"))?))
}

fn carried(index: usize, buffer: &Record) -> Option<Carried<'_>> {
    let arrival = buffer.stamp("observed")?;
    let cursor = buffer.field("metas").and_then(|metas| metas.get("Cursor"));
    let named = cursor.filter(|cursor| cursor.get("id").and_then(Native::as_u64).unwrap_or(0) != 0);
    let image = named.and_then(|cursor| {
        let bitmap = cursor.get("bitmap")?;
        Some(Image {
            width: bitmap.get("width")?.as_u64()?,
            height: bitmap.get("height")?.as_u64()?,
            hotspot: point(cursor.get("hotspot")).unwrap_or((0, 0)),
            sha256: bitmap
                .at(&["image", "sha256"])
                .and_then(Native::as_str)
                .map(str::to_owned),
        })
    });
    Some(Carried {
        index,
        arrival,
        block: cursor.is_some(),
        position: named.and_then(|cursor| point(cursor.get("position"))),
        image,
        frame: buffer
            .field("datas")
            .and_then(Native::as_list)
            .and_then(<[Native]>::first)
            .and_then(|data| data.at(&["chunk", "size"]))
            .and_then(Native::as_u64)
            .is_some_and(|size| size > 0),
    })
}

/// The buffers of the stream that has the most, each with its index in the
/// capture.
fn buffers(records: &[Record]) -> Vec<Carried<'_>> {
    let node = cast_timing::busiest_node(records);
    records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.mechanism_id == MECHANISM_ID && r.member == "buffer")
        .filter(|(_, r)| r.resource.as_ref().map(|resource| resource.id) == node)
        .filter_map(|(index, r)| carried(index, r))
        .collect()
}

/// A change the buffers showed, with the buffer that carried it.
struct Changes<'a> {
    /// Buffers whose position differs from the last buffer that named one.
    positions: Vec<&'a Carried<'a>>,
    /// Buffers that carried an image other than the last one carried, the
    /// first image not among them: It is the first seen, and no change.
    images: Vec<&'a Carried<'a>>,
    /// Of `images`, those whose hotspot differs from the image before.
    hotspots: usize,
}

fn changes<'a>(buffers: &'a [Carried<'a>]) -> Changes<'a> {
    let mut found = Changes {
        positions: Vec::new(),
        images: Vec::new(),
        hotspots: 0,
    };
    let mut last_position = None;
    let mut last_image: Option<&Image> = None;
    for buffer in buffers {
        if let Some(position) = buffer.position {
            if last_position.is_some_and(|last| last != position) {
                found.positions.push(buffer);
            }
            last_position = Some(position);
        }
        if let Some(image) = &buffer.image {
            if let Some(last) = last_image.filter(|last| *last != image) {
                found.images.push(buffer);
                if last.hotspot != image.hotspot {
                    found.hotspots += 1;
                }
            }
            last_image = Some(image);
        }
    }
    found
}

/// From each buffer that carried a new position and no frame to the next
/// buffer that carried a frame.
fn position_to_frame(buffers: &[Carried<'_>], moved: &[&Carried<'_>]) -> Vec<MeasuredDuration> {
    moved
        .iter()
        .filter(|buffer| !buffer.frame)
        .filter_map(|buffer| {
            let next = buffers
                .iter()
                .find(|later| later.index > buffer.index && later.frame)?;
            Some(MeasuredDuration::between(
                buffer.arrival.clone(),
                next.arrival.clone(),
            ))
        })
        .collect()
}

/// What a capture's screen cast shows of the cursor.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct CursorSeen {
    /// The cursor mode the session asked the portal for, by the portal's
    /// name for it. Absent when the capture holds no such request.
    pub asked_for: Option<String>,
    /// Buffers of the stream that was looked at.
    pub buffers: usize,
    /// Buffers that carried a cursor metadata block.
    pub with_metadata: usize,
    /// Of those, buffers whose block names a cursor: Its `id` is not 0.
    pub with_a_cursor: usize,
    /// Buffers whose cursor position differs from the last buffer that
    /// named one.
    pub position_changes: usize,
    /// Of those, the ones that came with a frame, and the ones that came in
    /// a buffer whose first chunk holds no bytes.
    pub position_changes_with_a_frame: usize,
    pub position_changes_alone: usize,
    /// Buffers that carried a bitmap.
    pub bitmaps: usize,
    /// Buffers that carried an image other than the one before, by its
    /// size, its hotspot or its hash.
    pub image_changes: usize,
    /// Of those, the ones whose hotspot differs.
    pub hotspot_changes: usize,
    /// The images told apart by their hash.
    pub distinct_images: usize,
    /// Bitmaps whose image was not hashed, with each reason and how often.
    pub images_not_hashed: usize,
    /// Each size a bitmap came in, as `<width>x<height>`.
    pub image_sizes: Vec<String>,
    /// The intervals between successive position changes, by the arrival
    /// of the buffers that carried them.
    pub position_interval: IntervalSeries,
    /// One second divided by the median of those. An estimate.
    pub estimated_position_rate_hz: Option<f64>,
    /// From a position that came alone to the next buffer with a frame.
    pub position_to_frame: Option<Distribution>,
    /// The records of the buffers that carried a cursor block.
    #[serde(skip)]
    pub records: Vec<usize>,
}

impl CursorSeen {
    /// Whether the session asked for the cursor as metadata.
    pub(crate) fn asked_as_metadata(&self) -> bool {
        self.asked_for.as_deref() == Some(AS_METADATA)
    }
}

/// The cursor mode a capture's screen cast session asked for.
fn asked_for(records: &[Record]) -> Option<String> {
    records
        .iter()
        .filter(|r| r.mechanism_id == MECHANISM_ID && r.member == "sources_requested")
        .find_map(|r| r.payload.at(&["cursor_mode", "name"])?.as_str())
        .map(str::to_owned)
}

/// What a capture's screen cast shows of the cursor. Nothing for a capture
/// whose session did not ask for the cursor as metadata and whose buffers
/// carry no cursor block: There is nothing to say.
pub(crate) fn read(records: &[Record]) -> Option<CursorSeen> {
    let asked_for = asked_for(records);
    let buffers = buffers(records);
    let with_metadata = buffers.iter().filter(|b| b.block).count();
    if asked_for.as_deref() != Some(AS_METADATA) && with_metadata == 0 {
        return None;
    }
    let found = changes(&buffers);
    let moved_at: Vec<&Stamp> = found.positions.iter().map(|b| b.arrival).collect();
    let position_interval = intervals::between_successive(&moved_at);
    let images: Vec<&Image> = buffers.iter().filter_map(|b| b.image.as_ref()).collect();
    let hashes: BTreeSet<&str> = images
        .iter()
        .filter_map(|image| image.sha256.as_deref())
        .collect();
    let sizes: BTreeSet<(u64, u64)> = images
        .iter()
        .map(|image| (image.width, image.height))
        .collect();
    let with_a_frame = found.positions.iter().filter(|b| b.frame).count();
    Some(CursorSeen {
        asked_for,
        buffers: buffers.len(),
        with_metadata,
        with_a_cursor: buffers.iter().filter(|b| b.position.is_some()).count(),
        position_changes: found.positions.len(),
        position_changes_with_a_frame: with_a_frame,
        position_changes_alone: found.positions.len() - with_a_frame,
        bitmaps: images.len(),
        image_changes: found.images.len(),
        hotspot_changes: found.hotspots,
        distinct_images: hashes.len(),
        images_not_hashed: images.iter().filter(|i| i.sha256.is_none()).count(),
        image_sizes: sizes
            .iter()
            .map(|(width, height)| format!("{width}x{height}"))
            .collect(),
        estimated_position_rate_hz: position_interval.estimated_rate_hz(),
        position_interval,
        position_to_frame: Distribution::of_durations(&position_to_frame(
            &buffers,
            &found.positions,
        )),
        records: buffers
            .iter()
            .filter(|b| b.block)
            .map(|b| b.index)
            .collect(),
    })
}

/// One figure of the cursor, as the timing report takes it.
pub(crate) struct Series {
    pub name: &'static str,
    pub about: &'static str,
    pub spans: Vec<MeasuredDuration>,
}

/// The cursor's figures of one capture.
pub(crate) fn series(records: &[Record]) -> Vec<Series> {
    let buffers = buffers(records);
    let found = changes(&buffers);
    let arrivals = |carried: &[&Carried<'_>]| -> Vec<MeasuredDuration> {
        let stamps: Vec<&Stamp> = carried.iter().map(|b| b.arrival).collect();
        intervals::successive(&stamps)
    };
    vec![
        Series {
            name: POSITION_INTERVAL,
            about: ABOUT_POSITION_INTERVAL,
            spans: arrivals(&found.positions),
        },
        Series {
            name: IMAGE_INTERVAL,
            about: ABOUT_IMAGE_INTERVAL,
            spans: arrivals(&found.images),
        },
        Series {
            name: POSITION_TO_FRAME,
            about: ABOUT_POSITION_TO_FRAME,
            spans: position_to_frame(&buffers, &found.positions),
        },
    ]
}

/// Whether a record is a pointer motion a driver requested.
fn is_motion(record: &Record) -> bool {
    record.mechanism_id.starts_with("inject-")
        && matches!(record.member.as_str(), "motion" | "motion_absolute")
}

/// From each pointer motion a driver requested to the first buffer of the
/// screen cast after it whose cursor position differs. A motion no such
/// buffer followed before the next motion was requested has no length.
/// `records` is every record of captures that name one machine and one
/// boot, which the caller has checked. Nothing where they hold no motion or
/// no cast.
pub(crate) fn series_with_injection(records: &[Record]) -> Option<Series> {
    let mut motions: Vec<&Stamp> = records
        .iter()
        .filter(|r| is_motion(r))
        .filter_map(|r| r.stamp("requested"))
        .collect();
    motions.sort_by_key(|stamp| stamp.value_ns);
    let buffers = buffers(records);
    if motions.is_empty() || buffers.is_empty() {
        return None;
    }
    let moved = changes(&buffers).positions;
    let spans: Vec<MeasuredDuration> = motions
        .iter()
        .enumerate()
        .filter_map(|(place, requested)| {
            let until = motions
                .get(place + 1)
                .map_or(u64::MAX, |next| next.value_ns);
            let shown = moved.iter().find(|buffer| {
                buffer.arrival.value_ns >= requested.value_ns && buffer.arrival.value_ns < until
            })?;
            Some(MeasuredDuration::between(
                (*requested).clone(),
                shown.arrival.clone(),
            ))
        })
        .collect();
    Some(Series {
        name: MOTION_TO_POSITION,
        about: ABOUT_MOTION_TO_POSITION,
        spans,
    })
}

/// What the cursor's metadata came to, as lines for a person.
#[cfg(any(test, feature = "capture"))]
pub(crate) fn to_text(seen: &CursorSeen) -> String {
    use std::fmt::Write;

    let mut out = String::new();
    let asked = seen
        .asked_for
        .as_deref()
        .map_or_else(|| "not recorded".to_owned(), str::to_owned);
    let _ = writeln!(
        out,
        "Cursor metadata (cursor mode asked for: {asked}): {} of {} buffer(s) carried a cursor \
         block, {} of them naming a cursor",
        seen.with_metadata, seen.buffers, seen.with_a_cursor
    );
    if seen.with_metadata == 0 {
        return out;
    }
    let _ = writeln!(
        out,
        "  Position: changed in {} buffer(s), {} with a frame and {} in a buffer with none",
        seen.position_changes, seen.position_changes_with_a_frame, seen.position_changes_alone
    );
    if let Some(rate) = seen.estimated_position_rate_hz {
        let _ = writeln!(
            out,
            "  Estimated rate of position updates: {rate:.1} per second (an estimate, one second \
             divided by the median interval between them; {ABOUT_POSITION_RATE})"
        );
    }
    if let Some(waited) = &seen.position_to_frame {
        let _ = writeln!(
            out,
            "  A position that came alone was followed by a buffer with a frame after {:.2} ms \
             (median of {}; as long as the screen stays unchanged, and no latency)",
            waited.median_ns as f64 / 1e6,
            waited.count
        );
    }
    let _ = writeln!(
        out,
        "  Image: {} buffer(s) carried a bitmap{}; it changed {} time(s) ({} with another \
         hotspot); {} distinct image(s) by hash{}. No image is stored.",
        seen.bitmaps,
        if seen.image_sizes.is_empty() {
            String::new()
        } else {
            format!(" ({})", seen.image_sizes.join(", "))
        },
        seen.image_changes,
        seen.hotspot_changes,
        seen.distinct_images,
        if seen.images_not_hashed == 0 {
            String::new()
        } else {
            format!("; {} not hashed", seen.images_not_hashed)
        }
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Kind, Phase, Resource};
    use crate::timing::ClockSource;

    const MS: u64 = 1_000_000;

    fn map(pairs: Vec<(&str, Native)>) -> Native {
        Native::Map(
            pairs
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    fn xy(x: i32, y: i32) -> Native {
        map(vec![("x", Native::I32(x)), ("y", Native::I32(y))])
    }

    /// What a buffer's cursor block holds: Nothing, `id` 0, a position, or
    /// a position with an image of this hash and hotspot.
    #[derive(Clone, Copy)]
    enum Cursor {
        NoBlock,
        Unnamed,
        At(i32, i32),
        Image(i32, i32, &'static str, i32),
        Unhashed(i32, i32),
    }

    fn cursor_block(cursor: Cursor) -> Option<Native> {
        let block = |id: u32, at: (i32, i32), hotspot: i32, bitmap: Option<Native>| {
            let mut fields = vec![
                ("id", Native::U32(id)),
                ("flags", Native::U32(0)),
                ("position", xy(at.0, at.1)),
                ("hotspot", xy(hotspot, hotspot)),
                (
                    "bitmap_offset",
                    Native::U32(if bitmap.is_some() { 28 } else { 0 }),
                ),
            ];
            fields.extend(bitmap.map(|bitmap| ("bitmap", bitmap)));
            map(fields)
        };
        let bitmap = |image: Native| {
            map(vec![
                ("width", Native::U32(24)),
                ("height", Native::U32(24)),
                ("stride", Native::I32(96)),
                ("offset", Native::U32(20)),
                ("image", image),
            ])
        };
        match cursor {
            Cursor::NoBlock => None,
            Cursor::Unnamed => Some(block(0, (0, 0), 0, None)),
            Cursor::At(x, y) => Some(block(1, (x, y), 4, None)),
            Cursor::Image(x, y, hash, hotspot) => Some(block(
                1,
                (x, y),
                hotspot,
                Some(bitmap(map(vec![
                    ("length", Native::U64(2304)),
                    ("sha256", Native::Str(hash.to_owned())),
                ]))),
            )),
            Cursor::Unhashed(x, y) => Some(block(
                1,
                (x, y),
                4,
                Some(bitmap(Native::not_read("not asked"))),
            )),
        }
    }

    fn buffer(node: u64, at_ms: u64, bytes: u32, cursor: Cursor) -> Record {
        let mut metas = Vec::new();
        metas.extend(cursor_block(cursor).map(|block| ("Cursor", block)));
        let mut record = Record::observed_at(
            (MECHANISM_ID, "capture.portal_screencast"),
            "buffer",
            Kind::Event,
            map(vec![
                (
                    "datas",
                    Native::List(vec![map(vec![(
                        "chunk",
                        map(vec![("size", Native::U32(bytes))]),
                    )])]),
                ),
                ("metas", map(metas)),
            ]),
            at_ms * MS,
        );
        record.resource = Some(Resource {
            kind: "stream".to_owned(),
            id: node,
            phase: Phase::Updated,
        });
        record
    }

    fn asked(mode: &str) -> Record {
        Record::observed_at(
            (MECHANISM_ID, "capture.portal_screencast"),
            "sources_requested",
            Kind::Event,
            map(vec![(
                "cursor_mode",
                map(vec![
                    ("raw", Native::U32(4)),
                    ("name", Native::Str(mode.to_owned())),
                ]),
            )]),
            1,
        )
    }

    const FRAME: u32 = 8_294_400;

    /// A pointer that moves across a screen that changes now and then.
    fn moving() -> Vec<Record> {
        vec![
            asked("metadata"),
            buffer(64, 100, FRAME, Cursor::Image(10, 10, "aa", 4)),
            buffer(64, 108, 0, Cursor::At(12, 10)),
            buffer(64, 116, 0, Cursor::At(14, 10)),
            buffer(64, 124, FRAME, Cursor::At(16, 10)),
            // The pointer rests: The block is there and says the same.
            buffer(64, 140, FRAME, Cursor::At(16, 10)),
            // Over a text field: Another image, with another hotspot.
            buffer(64, 148, 0, Cursor::Image(18, 10, "bb", 12)),
            buffer(64, 156, 0, Cursor::Unnamed),
            buffer(64, 164, FRAME, Cursor::NoBlock),
            buffer(64, 172, 0, Cursor::Image(20, 10, "bb", 12)),
        ]
    }

    #[test]
    fn position_and_image_changes_are_counted_between_the_buffers_that_named_a_cursor() {
        let seen = read(&moving()).unwrap();
        assert!(seen.asked_as_metadata());
        assert_eq!(seen.buffers, 9);
        // One buffer had no block, and one a block that names no cursor.
        assert_eq!((seen.with_metadata, seen.with_a_cursor), (8, 7));
        // 10, 12, 14, 16, 16, 18, 20: Five changes, the first position being
        // the first seen and the rest no change.
        assert_eq!(seen.position_changes, 5);
        assert_eq!(
            (
                seen.position_changes_with_a_frame,
                seen.position_changes_alone
            ),
            (1, 4)
        );
        // Three bitmaps, two images, one change, with another hotspot. The
        // same image sent again is no change.
        assert_eq!(
            (
                seen.bitmaps,
                seen.image_changes,
                seen.hotspot_changes,
                seen.distinct_images
            ),
            (3, 1, 1, 2)
        );
        assert_eq!(seen.images_not_hashed, 0);
        assert_eq!(seen.image_sizes, ["24x24"]);
        assert_eq!(seen.records, [1, 2, 3, 4, 5, 6, 7, 9]);

        // The changes arrived at 108, 116, 124, 148 and 172.
        assert_eq!(
            seen.position_interval
                .distribution
                .as_ref()
                .map(|lengths| lengths.count),
            Some(4)
        );
        assert_eq!(seen.position_interval.median_ns(), Some(8 * MS));
        assert!((seen.estimated_position_rate_hz.unwrap() - 125.0).abs() < 1e-6);
        // Alone at 108 and 116, a frame at 124; alone at 148, a frame at
        // 164; alone at 172, and no frame after it.
        let waited = seen.position_to_frame.as_ref().unwrap();
        assert_eq!(waited.count, 3);
        assert_eq!((waited.min_ns, waited.max_ns), (8 * MS, 16 * MS));

        let said = to_text(&seen);
        assert!(
            said.starts_with(
                "Cursor metadata (cursor mode asked for: metadata): 8 of 9 buffer(s) carried a \
                 cursor block, 7 of them naming a cursor"
            ),
            "{said}"
        );
        assert!(
            said.contains("changed in 5 buffer(s), 1 with a frame and 4 in a buffer with none")
        );
        assert!(said.contains("2 distinct image(s) by hash. No image is stored."));
    }

    #[test]
    fn the_figures_are_the_arrivals_of_the_buffers_that_carried_a_change() {
        let records = moving();
        let figures = series(&records);
        let lengths = |name: &str| -> Vec<u64> {
            figures
                .iter()
                .find(|series| series.name == name)
                .unwrap()
                .spans
                .iter()
                .filter_map(MeasuredDuration::elapsed_ns)
                .collect()
        };
        assert_eq!(
            lengths(POSITION_INTERVAL),
            [8 * MS, 8 * MS, 24 * MS, 24 * MS]
        );
        // One change of image, so no interval between two.
        assert_eq!(lengths(IMAGE_INTERVAL), Vec::<u64>::new());
        assert_eq!(lengths(POSITION_TO_FRAME), [16 * MS, 8 * MS, 16 * MS]);
        // Every stamp is the instrument's.
        assert!(figures.iter().all(|series| {
            series
                .spans
                .iter()
                .all(|span| span.start.clock == ClockSource::InstrumentArrival)
        }));
    }

    #[test]
    fn a_stream_that_was_not_asked_for_the_cursor_and_carries_none_has_nothing_to_say() {
        let embedded = vec![
            asked("embedded"),
            buffer(64, 100, FRAME, Cursor::NoBlock),
            buffer(64, 116, FRAME, Cursor::NoBlock),
        ];
        assert!(read(&embedded).is_none());
        assert!(
            series(&embedded)
                .iter()
                .all(|series| series.spans.is_empty())
        );

        // Asked for and never carried is something to say, and so is a
        // block nobody asked for.
        let never = vec![asked("metadata"), buffer(64, 100, FRAME, Cursor::NoBlock)];
        let seen = read(&never).unwrap();
        assert_eq!((seen.buffers, seen.with_metadata), (1, 0));
        assert!(to_text(&seen).ends_with("0 of them naming a cursor\n"));
        let unasked = vec![asked("embedded"), buffer(64, 100, FRAME, Cursor::At(1, 1))];
        assert!(!read(&unasked).unwrap().asked_as_metadata());

        // An image that was not hashed is told apart by its size and its
        // hotspot only, and counted as not hashed.
        let unhashed = vec![
            asked("metadata"),
            buffer(64, 100, FRAME, Cursor::Unhashed(1, 1)),
            buffer(64, 116, FRAME, Cursor::Unhashed(2, 1)),
        ];
        let seen = read(&unhashed).unwrap();
        assert_eq!(
            (seen.bitmaps, seen.images_not_hashed, seen.distinct_images),
            (2, 2, 0)
        );
        assert_eq!(seen.image_changes, 0);

        // The stream with the most buffers is the one looked at.
        let mut two = moving();
        two.push(buffer(91, 300, FRAME, Cursor::At(500, 500)));
        assert_eq!(read(&two).unwrap().buffers, 9);
    }

    fn motion(route: &str, member: &str, requested_ms: u64) -> Record {
        let mut record = Record::observed_at(
            (
                match route {
                    "eis" => "inject-eis",
                    _ => "inject-wlr",
                },
                "input.inject",
            ),
            member,
            Kind::Event,
            map(Vec::new()),
            requested_ms * MS + 200_000,
        );
        record.stamps = vec![
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: requested_ms * MS,
                role: "requested".to_owned(),
            },
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: requested_ms * MS + 200_000,
                role: "sent".to_owned(),
            },
        ];
        record
    }

    #[test]
    fn a_requested_motion_is_set_against_the_first_buffer_after_it_whose_position_differs() {
        let mut records = moving();
        records.extend([
            // Before any buffer changed: The change at 108 follows it.
            motion("eis", "motion", 101),
            // The change at 116 follows this one, 6 ms later.
            motion("eis", "motion", 110),
            // Nothing changed between 126 and 130, when the next was asked.
            motion("wlr", "motion_absolute", 126),
            motion("wlr", "motion_absolute", 130),
            // After the last change: Nothing follows.
            motion("eis", "motion", 200),
            // A key is no motion.
            motion("eis", "key", 109),
        ]);
        let figure = series_with_injection(&records).unwrap();
        assert_eq!(figure.name, MOTION_TO_POSITION);
        let lengths: Vec<u64> = figure
            .spans
            .iter()
            .filter_map(MeasuredDuration::elapsed_ns)
            .collect();
        // Three of the five motions were followed.
        assert_eq!(lengths, [7 * MS, 6 * MS, 18 * MS]);

        // Without a motion, or without a cast, there is nothing to pair.
        assert!(series_with_injection(&moving()).is_none());
        assert!(series_with_injection(&[motion("eis", "motion", 5)]).is_none());
    }
}
