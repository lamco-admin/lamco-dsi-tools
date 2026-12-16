//! What the instrument asks of a screen cast's stream, as the bytes it sends.
//!
//! A stream's format is negotiated: The consumer says which formats it
//! accepts when it connects, the producer picks one, and the consumer answers
//! with the buffers and metadata it wants. The instrument imports no buffer
//! and reads no pixel, so it has no need of its own to prefer one format. It
//! offers what a consumer that can take either kind of memory offers, and what
//! the compositor then picks is the observation.
//!
//! The offer has two halves, and their order is the order of preference, as
//! `PipeWire` reads it: Each pixel format first with a `modifier` property,
//! which is how a consumer says it takes DMA-BUFs, then each again without
//! one, which is how it says it takes memory. Without a graphics stack to ask
//! which modifiers it could import, the instrument names the two that need no
//! such knowledge: `DRM_FORMAT_MOD_INVALID`, the implicit modifier, and
//! `DRM_FORMAT_MOD_LINEAR`. A compositor whose driver hands out only other
//! modifiers therefore falls to the memory formats here, as it would for any
//! consumer that named these two.
//!
//! A command that was asked to read the buffers' pixels may also be asked
//! for memory buffers only (`--memory-buffers`). The offer is then the second
//! half alone, and the answer to the chosen format takes memory and no
//! DMA-BUF: A compositor hands a DMA-BUF to a consumer that takes one even
//! where the format named no modifier. What the compositor does for such a
//! consumer is another path than the one it takes for a consumer of
//! DMA-BUFs, and the `stream_connect` record holds which was asked for.
//!
//! Which modifiers go with the DMA-BUF formats is the command's to say
//! (`--modifiers`, [`offer`]). The two above are the default, and the offer
//! is then byte for byte what it was before there was a choice. Asked for
//! every modifier the node lists, the instrument reads the node's
//! `EnumFormat` parameters before it connects and offers back, for each of
//! its four pixel formats, exactly the modifiers the node listed for that
//! format. Asked for a list, it offers those. Nothing has to be importable
//! here, since no buffer is mapped unless pixels are read: A layout this
//! process could not read is as valid an observation as one it could.
//!
//! This is the pure half: Bytes in, bytes out, and the tests read the bytes
//! back through `spa_pod`. The client that sends them is
//! `transport::screen_cast_stream`.

use super::drm_modifier::{self, ModifierChoice, ModifiersOffered};
use super::spa_pod::bytes::{choice, fraction, id, int, object, words};
use super::spa_pod::{
    FORMAT_MEDIA_SUBTYPE, FORMAT_MEDIA_TYPE, FORMAT_VIDEO_FORMAT, META_KEY_TYPE, OBJECT_FORMAT,
    OBJECT_PARAM_BUFFERS, OBJECT_PARAM_META, TYPE_FRACTION, TYPE_INT, TYPE_LONG, TYPE_RECTANGLE,
};

/// `SPA_PARAM_EnumFormat`, `SPA_PARAM_Buffers` and `SPA_PARAM_Meta`.
const PARAM_ENUM_FORMAT: u32 = 3;
const PARAM_BUFFERS: u32 = 5;
const PARAM_META: u32 = 6;

/// `SPA_MEDIA_TYPE_video` and `SPA_MEDIA_SUBTYPE_raw`.
const MEDIA_TYPE_VIDEO: u32 = 2;
const MEDIA_SUBTYPE_RAW: u32 = 1;

const FORMAT_VIDEO_MODIFIER: u32 = 0x20002;
const FORMAT_VIDEO_SIZE: u32 = 0x20003;
const FORMAT_VIDEO_FRAMERATE: u32 = 0x20004;
const FORMAT_VIDEO_MAX_FRAMERATE: u32 = 0x20005;

/// `SPA_PARAM_BUFFERS_dataType` and `SPA_PARAM_META_size`.
const BUFFERS_DATA_TYPE: u32 = 6;
const META_KEY_SIZE: u32 = 2;

/// `enum spa_choice_type`.
const CHOICE_RANGE: u32 = 1;
const CHOICE_ENUM: u32 = 3;
const CHOICE_FLAGS: u32 = 4;

/// `SPA_POD_PROP_FLAG_MANDATORY | SPA_POD_PROP_FLAG_DONT_FIXATE`: What the
/// modifier property of a DMA-BUF offer carries. The producer then fixes the
/// modifier, since it is the side that allocates.
const MODIFIER_PROP_FLAGS: u32 = (1 << 3) | (1 << 4);

#[cfg(test)]
use super::pixel_formats::PIXEL_FORMATS;

/// The modifiers offered with each DMA-BUF format unless a command says
/// otherwise: `DRM_FORMAT_MOD_INVALID` (the modifier is implicit) and
/// `DRM_FORMAT_MOD_LINEAR`.
pub(crate) const MODIFIERS: [u64; 2] = [drm_modifier::INVALID, drm_modifier::LINEAR];

/// The size range accepted: A default, then the smallest and the largest.
/// The largest is beyond any output, so that the size is the producer's.
const SIZE_RANGE: [(u32, u32); 3] = [(1920, 1080), (1, 1), (16384, 16384)];

/// The range of the highest frame rate accepted, as fractions: A default,
/// then the lowest and the highest.
const MAX_FRAMERATE_RANGE: [(u32, u32); 3] = [(60, 1), (1, 1), (1000, 1)];

/// `enum spa_data_type` as a mask: `MemPtr`, `MemFd` and `DmaBuf`.
pub(crate) const DATA_TYPES_ACCEPTED: i32 = (1 << 1) | (1 << 2) | (1 << 3);

/// The same without `DmaBuf`, for a consumer that asked for memory only.
pub(crate) const MEMORY_DATA_TYPES: i32 = (1 << 1) | (1 << 2);

/// `enum spa_meta_type`.
const META_HEADER: u32 = 1;
const META_VIDEO_CROP: u32 = 2;
const META_VIDEO_DAMAGE: u32 = 3;
const META_CURSOR: u32 = 5;
const META_VIDEO_TRANSFORM: u32 = 8;

/// The sizes of SPA's metadata structures. Each is made of 32 and 64 bit
/// fields only and has the same size on every machine.
const SIZE_OF_META_HEADER: i32 = 32;
const SIZE_OF_META_REGION: i32 = 16;
const SIZE_OF_META_CURSOR: i32 = 28;
const SIZE_OF_META_BITMAP: i32 = 20;
const SIZE_OF_META_VIDEO_TRANSFORM: i32 = 4;

/// The most damage regions asked for in one buffer.
const DAMAGE_REGIONS: i32 = 16;

/// The cursor metadata for a bitmap of `side` by `side` pixels of four bytes:
/// The structure, the bitmap's own, and the pixels.
const fn cursor_meta_size(side: i32) -> i32 {
    SIZE_OF_META_CURSOR + SIZE_OF_META_BITMAP + side * side * 4
}

fn pairs(values: &[(u32, u32)]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|(first, second)| words(&[*first, *second]))
        .collect()
}

/// One `EnumFormat` object: Raw video in `pixel_format`, of any size and any
/// frame rate, with the modifier property when DMA-BUFs are meant, which is
/// when `modifiers` names any. The first is the default of the choice.
pub(crate) fn video_format(pixel_format: u32, modifiers: &[u64]) -> Vec<u8> {
    let mut properties = vec![
        (FORMAT_MEDIA_TYPE, 0, id(MEDIA_TYPE_VIDEO)),
        (FORMAT_MEDIA_SUBTYPE, 0, id(MEDIA_SUBTYPE_RAW)),
        (FORMAT_VIDEO_FORMAT, 0, id(pixel_format)),
    ];
    if let Some(default) = modifiers.first() {
        // An Enum choice is its default and then every alternative, the
        // default among them.
        let values: Vec<u8> = std::iter::once(default)
            .chain(modifiers)
            .flat_map(|modifier| modifier.to_ne_bytes())
            .collect();
        properties.push((
            FORMAT_VIDEO_MODIFIER,
            MODIFIER_PROP_FLAGS,
            choice(CHOICE_ENUM, TYPE_LONG, 8, &values),
        ));
    }
    properties.push((
        FORMAT_VIDEO_SIZE,
        0,
        choice(CHOICE_RANGE, TYPE_RECTANGLE, 8, &pairs(&SIZE_RANGE)),
    ));
    // A frame rate of 0/1 is a variable one, which a screen cast has: A frame
    // is produced when the screen changes.
    properties.push((FORMAT_VIDEO_FRAMERATE, 0, fraction(0, 1)));
    properties.push((
        FORMAT_VIDEO_MAX_FRAMERATE,
        0,
        choice(CHOICE_RANGE, TYPE_FRACTION, 8, &pairs(&MAX_FRAMERATE_RANGE)),
    ));
    object(OBJECT_FORMAT, PARAM_ENUM_FORMAT, &properties)
}

/// The formats the instrument says it accepts when it connects its stream
/// and was asked for nothing else: Every pixel format as DMA-BUF with the
/// two default modifiers, then every pixel format as memory.
#[cfg(test)]
pub(crate) fn accepted_formats() -> Vec<Vec<u8>> {
    offer(&PIXEL_FORMATS, &ModifierChoice::Auto, false, None).formats
}

/// The formats of a consumer that takes memory only: Every pixel format with
/// no modifier property.
pub(crate) fn memory_formats(pixel_formats: &[u32]) -> Vec<Vec<u8>> {
    pixel_formats
        .iter()
        .map(|pixel_format| video_format(*pixel_format, &[]))
        .collect()
}

/// What the instrument offers when it connects its stream: The formats, as
/// the bytes sent, and the modifiers among them, for the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    pub formats: Vec<Vec<u8>>,
    pub modifiers: ModifiersOffered,
}

/// The modifiers a node lists for each pixel format, from the bytes of its
/// `EnumFormat` parameters: Each format once, in the order first listed,
/// with each of its modifiers once, in the order listed.
pub(crate) fn listed_by_node(params: &[Vec<u8>]) -> Vec<(u32, Vec<u64>)> {
    let mut by_format: Vec<(u32, Vec<u64>)> = Vec::new();
    for param in params {
        let parsed = super::spa_pod::parse(param);
        let Some((listed, _)) = drm_modifier::listed_in(&parsed) else {
            continue;
        };
        for pixel_format in drm_modifier::pixel_formats_in(&parsed) {
            let at = by_format
                .iter()
                .position(|(known, _)| *known == pixel_format)
                .unwrap_or_else(|| {
                    by_format.push((pixel_format, Vec::new()));
                    by_format.len() - 1
                });
            for modifier in &listed {
                if !by_format[at].1.contains(modifier) {
                    by_format[at].1.push(*modifier);
                }
            }
        }
    }
    by_format
}

const NODE_NOT_READ: &str = "the node's formats were not read before the stream was connected, \
     so the two default modifiers were offered";
const NODE_LISTS_NONE: &str = "the node lists no modifier for any of the four pixel formats the \
     instrument offers, so no DMA-BUF format was offered";

/// Whether a node's `EnumFormat` parameters list a modifier for none of the
/// pixel formats the instrument offers, which is what an offer of `all` is
/// then made of: Memory formats alone. A node that has listed nothing yet is
/// one of them.
pub(crate) fn lists_no_dmabuf_format(params: &[Vec<u8>], pixel_formats: &[u32]) -> bool {
    let listed = listed_by_node(params);
    !pixel_formats.iter().any(|pixel_format| {
        listed
            .iter()
            .any(|(known, modifiers)| known == pixel_format && !modifiers.is_empty())
    })
}

impl Offer {
    /// Say that the node's formats were read a second time, `after_ms`
    /// milliseconds after the first answer listed no modifier, and what the
    /// second showed. The record of the connection then holds both, so that
    /// a run that asked for DMA-BUFs and got memory says which of the two
    /// readings it rests on.
    pub(crate) fn note_reread(&mut self, after_ms: u64) {
        let note = if self.modifiers.by_format.is_empty() {
            format!(
                "the node listed no modifier for any of the four pixel formats the instrument \
                 offers, and listed none when its formats were read again {after_ms} ms later, so \
                 no DMA-BUF format was offered"
            )
        } else {
            format!(
                "the node listed no modifier when its formats were first read, and listed them \
                 when they were read again {after_ms} ms later; the later reading was offered"
            )
        };
        self.modifiers.note = Some(note);
    }
}

/// The offer of a connection. `asked` is what the command said of
/// modifiers; `memory_only` is a consumer that takes no DMA-BUF, which
/// offers no modifier whatever was asked; `node_formats` is the node's
/// `EnumFormat` parameters when they were read first, which is what `all`
/// is made from.
///
/// Every pixel format that has a modifier to offer goes first, as a
/// DMA-BUF, and then every pixel format as memory. `all` without the node's
/// formats falls back to the default and says so, and so does `all` on a
/// node that lists no modifier, which then offers memory alone.
pub(crate) fn offer(
    pixel_formats: &[u32],
    asked: &ModifierChoice,
    memory_only: bool,
    node_formats: Option<&[Vec<u8>]>,
) -> Offer {
    if memory_only {
        return Offer {
            formats: memory_formats(pixel_formats),
            modifiers: ModifiersOffered {
                asked: asked.clone(),
                by_format: Vec::new(),
                note: None,
            },
        };
    }
    let same_for_each = |modifiers: &[u64]| -> Vec<(u32, Vec<u64>)> {
        pixel_formats
            .iter()
            .map(|pixel_format| (*pixel_format, modifiers.to_vec()))
            .collect()
    };
    let (by_format, note) = match (asked, node_formats) {
        (ModifierChoice::Auto, _) => (same_for_each(&MODIFIERS), None),
        (ModifierChoice::Linear, _) => (same_for_each(&[drm_modifier::LINEAR]), None),
        (ModifierChoice::Listed(listed), _) => (same_for_each(listed), None),
        (ModifierChoice::All, None) => (same_for_each(&MODIFIERS), Some(NODE_NOT_READ)),
        (ModifierChoice::All, Some(params)) => {
            let listed = listed_by_node(params);
            let offered: Vec<(u32, Vec<u64>)> = pixel_formats
                .iter()
                .filter_map(|pixel_format| {
                    listed
                        .iter()
                        .find(|(known, modifiers)| known == pixel_format && !modifiers.is_empty())
                        .cloned()
                })
                .collect();
            let note = offered.is_empty().then_some(NODE_LISTS_NONE);
            (offered, note)
        }
    };
    let formats = by_format
        .iter()
        .map(|(pixel_format, modifiers)| video_format(*pixel_format, modifiers))
        .chain(memory_formats(pixel_formats))
        .collect();
    Offer {
        formats,
        modifiers: ModifiersOffered {
            asked: asked.clone(),
            by_format,
            note: note.map(str::to_owned),
        },
    }
}

fn meta(kind: u32, size: Vec<u8>) -> Vec<u8> {
    object(
        OBJECT_PARAM_META,
        PARAM_META,
        &[(META_KEY_TYPE, 0, id(kind)), (META_KEY_SIZE, 0, size)],
    )
}

fn int_range(default: i32, least: i32, most: i32) -> Vec<u8> {
    let values: Vec<u8> = [default, least, most]
        .into_iter()
        .flat_map(i32::to_ne_bytes)
        .collect();
    choice(CHOICE_RANGE, TYPE_INT, 4, &values)
}

/// What the instrument answers a chosen format with: The kinds of memory it
/// takes buffers in, and each metadata block it asks the producer to attach.
/// A producer attaches only what both sides named, so a block missing from a
/// buffer was not on offer from the producer.
pub(crate) fn buffer_requirements() -> Vec<Vec<u8>> {
    requirements(DATA_TYPES_ACCEPTED)
}

/// The same answer from a consumer that takes memory and no DMA-BUF.
pub(crate) fn memory_requirements() -> Vec<Vec<u8>> {
    requirements(MEMORY_DATA_TYPES)
}

fn requirements(data_types: i32) -> Vec<Vec<u8>> {
    vec![
        object(
            OBJECT_PARAM_BUFFERS,
            PARAM_BUFFERS,
            &[(
                BUFFERS_DATA_TYPE,
                0,
                choice(CHOICE_FLAGS, TYPE_INT, 4, &data_types.to_ne_bytes()),
            )],
        ),
        meta(META_HEADER, int(SIZE_OF_META_HEADER)),
        meta(META_VIDEO_CROP, int(SIZE_OF_META_REGION)),
        meta(
            META_VIDEO_DAMAGE,
            int_range(
                SIZE_OF_META_REGION * DAMAGE_REGIONS,
                SIZE_OF_META_REGION,
                SIZE_OF_META_REGION * DAMAGE_REGIONS,
            ),
        ),
        meta(
            META_CURSOR,
            int_range(
                cursor_meta_size(64),
                cursor_meta_size(1),
                cursor_meta_size(1024),
            ),
        ),
        meta(META_VIDEO_TRANSFORM, int(SIZE_OF_META_VIDEO_TRANSFORM)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissect::capture::spa_pod::parse;
    use crate::record::Native;

    fn property<'a>(parsed: &'a Native, key: &str) -> Option<&'a Native> {
        parsed
            .get("properties")
            .and_then(Native::as_list)
            .unwrap()
            .iter()
            .find(|p| p.at(&["key", "name"]).and_then(Native::as_str) == Some(key))
    }

    fn name_at<'a>(parsed: &'a Native, key: &str, path: &[&str]) -> Option<&'a str> {
        property(parsed, key)?.at(path).and_then(Native::as_str)
    }

    #[test]
    fn every_pixel_format_is_offered_as_dma_buf_first_and_then_as_memory() {
        let offered: Vec<Native> = accepted_formats().iter().map(|pod| parse(pod)).collect();
        assert_eq!(offered.len(), 8);

        let pixel_formats: Vec<&str> = offered
            .iter()
            .map(|format| name_at(format, "format", &["value", "name"]).unwrap())
            .collect();
        assert_eq!(
            pixel_formats,
            [
                "BGRx", "BGRA", "RGBx", "RGBA", "BGRx", "BGRA", "RGBx", "RGBA"
            ]
        );
        let with_modifier: Vec<bool> = offered
            .iter()
            .map(|format| property(format, "modifier").is_some())
            .collect();
        assert_eq!(
            with_modifier,
            [true, true, true, true, false, false, false, false]
        );

        for format in &offered {
            assert!(format.why_not_read().is_none());
            assert_eq!(
                format.at(&["object_type", "name"]).and_then(Native::as_str),
                Some("Format")
            );
            assert_eq!(
                format.at(&["object_id", "name"]).and_then(Native::as_str),
                Some("EnumFormat")
            );
            assert_eq!(
                name_at(format, "mediaType", &["value", "name"]),
                Some("video")
            );
            assert_eq!(
                name_at(format, "mediaSubtype", &["value", "name"]),
                Some("raw")
            );
        }
    }

    #[test]
    fn a_consumer_of_memory_only_offers_no_modifier_and_takes_no_dma_buf() {
        let offered: Vec<Native> = memory_formats(&PIXEL_FORMATS)
            .iter()
            .map(|pod| parse(pod))
            .collect();
        assert_eq!(offered.len(), 4);
        assert!(
            offered
                .iter()
                .all(|format| property(format, "modifier").is_none())
        );
        // The four are the second half of the full offer, byte for byte.
        assert_eq!(memory_formats(&PIXEL_FORMATS), accepted_formats()[4..]);

        let all = buffer_requirements();
        let memory = memory_requirements();
        assert_eq!(all.len(), memory.len());
        // Only the kinds of memory differ, and the metadata asked for is the
        // same.
        assert_ne!(all[0], memory[0]);
        assert_eq!(all[1..], memory[1..]);
        assert_eq!(MEMORY_DATA_TYPES, DATA_TYPES_ACCEPTED & !(1 << 3));
        let types = parse(&memory[0]);
        let kinds = property(&types, "dataType").unwrap();
        assert!(
            kinds.to_text().contains(&MEMORY_DATA_TYPES.to_string()),
            "{}",
            kinds.to_text()
        );
    }

    #[test]
    fn a_dma_buf_offer_names_the_implicit_and_the_linear_modifier_and_leaves_fixing_to_the_producer()
     {
        let dma_buf = parse(&accepted_formats()[0]);
        let modifier = property(&dma_buf, "modifier").unwrap();
        assert_eq!(
            modifier.at(&["key", "raw"]).and_then(Native::as_u64),
            Some(0x20002)
        );
        assert_eq!(
            modifier.at(&["flags", "names"]).unwrap().to_text(),
            "[MANDATORY, DONT_FIXATE]"
        );
        assert_eq!(
            modifier
                .at(&["value", "choice", "name"])
                .and_then(Native::as_str),
            Some("Enum")
        );
        let values = modifier
            .at(&["value", "values"])
            .and_then(Native::as_list)
            .unwrap();
        // The default, then both alternatives.
        assert!(matches!(
            values,
            [
                Native::I64(0x00ff_ffff_ffff_ffff),
                Native::I64(0x00ff_ffff_ffff_ffff),
                Native::I64(0)
            ]
        ));
    }

    /// The modifiers of an offered format, as its parsed Enum choice lists
    /// them after the default.
    fn alternatives(pod: &[u8]) -> Vec<u64> {
        drm_modifier::listed_in(&parse(pod)).map_or_else(Vec::new, |(listed, _)| listed)
    }

    #[test]
    fn the_default_offer_is_the_one_made_before_there_was_a_choice() {
        let default = offer(&PIXEL_FORMATS, &ModifierChoice::Auto, false, None);
        assert_eq!(default.formats, accepted_formats());
        assert_eq!(default.formats.len(), 8);
        // The first DMA-BUF format, byte for byte: BGRx with the Enum
        // {INVALID; INVALID, LINEAR} under MANDATORY | DONT_FIXATE.
        let modifier = parse(&default.formats[0]);
        let modifier = property(&modifier, "modifier").unwrap();
        assert!(matches!(
            modifier.at(&["value", "values"]).and_then(Native::as_list),
            Some([
                Native::I64(0x00ff_ffff_ffff_ffff),
                Native::I64(0x00ff_ffff_ffff_ffff),
                Native::I64(0)
            ])
        ));
        assert_eq!(default.modifiers.asked, ModifierChoice::Auto);
        assert_eq!(default.modifiers.note, None);
        assert_eq!(
            default.modifiers.by_format,
            PIXEL_FORMATS.map(|format| (format, MODIFIERS.to_vec()))
        );
        // The node's formats change nothing unless they were asked for.
        let node = [video_format(8, &[0x0100_0000_0000_0009])];
        assert_eq!(
            offer(&PIXEL_FORMATS, &ModifierChoice::Auto, false, Some(&node)),
            default
        );
    }

    #[test]
    fn linear_and_a_list_offer_exactly_those_for_every_pixel_format() {
        let linear = offer(&PIXEL_FORMATS, &ModifierChoice::Linear, false, None);
        assert_eq!(linear.formats.len(), 8);
        for pod in &linear.formats[..4] {
            assert_eq!(alternatives(pod), [0]);
        }
        assert_eq!(linear.formats[4..], memory_formats(&PIXEL_FORMATS));

        let tiled = 0x0100_0000_0000_0009;
        let listed = offer(
            &PIXEL_FORMATS,
            &ModifierChoice::Listed(vec![tiled, 0]),
            false,
            None,
        );
        for pod in &listed.formats[..4] {
            assert_eq!(alternatives(pod), [tiled, 0]);
            // The first of a list is the default of the choice.
            let parsed = parse(pod);
            let values = property(&parsed, "modifier")
                .and_then(|p| p.at(&["value", "values"]))
                .and_then(Native::as_list)
                .unwrap();
            assert_eq!(values.len(), 3);
            assert!(matches!(values[0], Native::I64(0x0100_0000_0000_0009)));
        }
        assert_eq!(listed.modifiers.by_format[0], (8, vec![tiled, 0]));
    }

    #[test]
    fn all_offers_back_what_the_node_lists_for_each_of_the_four_formats() {
        let (tiled, compressed) = (0x0100_0000_0000_0009, 0x0100_0000_0000_000c);
        // The node lists BGRx with three modifiers, BGRA with one, a format
        // the instrument does not offer, and BGRx again as memory.
        let node = [
            video_format(8, &[tiled, compressed, drm_modifier::INVALID]),
            video_format(12, &[tiled]),
            video_format(39, &[tiled]),
            video_format(8, &[]),
        ];
        assert_eq!(
            listed_by_node(&node),
            [
                (8, vec![tiled, compressed, drm_modifier::INVALID]),
                (12, vec![tiled]),
                (39, vec![tiled])
            ]
        );
        let all = offer(&PIXEL_FORMATS, &ModifierChoice::All, false, Some(&node));
        assert_eq!(
            all.modifiers.by_format,
            [
                (8, vec![tiled, compressed, drm_modifier::INVALID]),
                (12, vec![tiled])
            ]
        );
        assert_eq!(all.modifiers.note, None);
        // Two DMA-BUF formats, then the four memory formats.
        assert_eq!(all.formats.len(), 6);
        assert_eq!(
            alternatives(&all.formats[0]),
            [tiled, compressed, drm_modifier::INVALID]
        );
        assert_eq!(alternatives(&all.formats[1]), [tiled]);
        assert_eq!(all.formats[2..], memory_formats(&PIXEL_FORMATS));
    }

    #[test]
    fn all_says_when_the_node_was_not_read_or_lists_no_modifier() {
        let unread = offer(&PIXEL_FORMATS, &ModifierChoice::All, false, None);
        assert_eq!(unread.formats, accepted_formats());
        assert!(unread.modifiers.note.unwrap().contains("were not read"));

        let memory_node = [video_format(8, &[])];
        let none = offer(
            &PIXEL_FORMATS,
            &ModifierChoice::All,
            false,
            Some(&memory_node),
        );
        assert_eq!(none.formats, memory_formats(&PIXEL_FORMATS));
        assert_eq!(none.modifiers.by_format, Vec::new());
        assert!(none.modifiers.note.unwrap().contains("lists no modifier"));

        // A consumer of memory only offers no modifier whatever was asked.
        let memory_only = offer(
            &PIXEL_FORMATS,
            &ModifierChoice::All,
            true,
            Some(&memory_node),
        );
        assert_eq!(memory_only.formats, memory_formats(&PIXEL_FORMATS));
        assert_eq!(memory_only.modifiers.note, None);
    }

    #[test]
    fn a_node_with_no_modifier_for_the_four_formats_is_told_from_one_that_has_one() {
        let none = |params: &[Vec<u8>]| lists_no_dmabuf_format(params, &PIXEL_FORMATS);
        assert!(none(&[]));
        assert!(none(&[video_format(8, &[])]));
        // A format the instrument does not offer, with a modifier, is no
        // DMA-BUF format of the instrument's.
        assert!(none(&[video_format(39, &[0])]));
        assert!(!none(&[
            video_format(8, &[]),
            video_format(11, &[0x0100_0000_0000_0009])
        ]));
        // What is offered is what the command named: A node that lists a
        // modifier for BGRx alone has none for a consumer of RGBx.
        let bgrx_only = [video_format(8, &[0])];
        assert!(!lists_no_dmabuf_format(&bgrx_only, &[8]));
        assert!(lists_no_dmabuf_format(&bgrx_only, &[7]));
    }

    #[test]
    fn the_formats_a_consumer_names_are_offered_in_its_order_as_dma_buf_and_then_as_memory() {
        let consumer = [7, 8];
        let offered = offer(&consumer, &ModifierChoice::Auto, false, None);
        assert_eq!(offered.formats.len(), 4);
        let pixel_names: Vec<String> = offered
            .formats
            .iter()
            .map(|pod| {
                name_at(&parse(pod), "format", &["value", "name"])
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(pixel_names, ["RGBx", "BGRx", "RGBx", "BGRx"]);
        let with_modifier: Vec<bool> = offered
            .formats
            .iter()
            .map(|pod| property(&parse(pod), "modifier").is_some())
            .collect();
        assert_eq!(with_modifier, [true, true, false, false]);
        assert_eq!(
            offered
                .modifiers
                .by_format
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            [7, 8]
        );
        assert_eq!(offered.formats[2..], memory_formats(&consumer));

        // A consumer of memory only offers its formats and no modifier, and
        // `all` offers back only what the node lists for the formats named.
        let memory = offer(&consumer, &ModifierChoice::Auto, true, None);
        assert_eq!(memory.formats, memory_formats(&consumer));
        let node = [
            video_format(8, &[0x0100_0000_0000_0009]),
            video_format(11, &[0]),
        ];
        let all = offer(&consumer, &ModifierChoice::All, false, Some(&node));
        assert_eq!(all.modifiers.by_format, [(8, vec![0x0100_0000_0000_0009])]);
        let no_match = offer(&[7], &ModifierChoice::All, false, Some(&node));
        assert_eq!(no_match.modifiers.by_format, Vec::new());
        assert!(no_match.modifiers.note.is_some());

        // The default is the offer made before there was a choice.
        assert_eq!(
            offer(&PIXEL_FORMATS, &ModifierChoice::Auto, false, None).formats,
            accepted_formats()
        );
    }

    #[test]
    fn a_second_reading_of_the_node_is_said_in_the_note_with_what_it_showed() {
        let memory_node = [video_format(8, &[])];
        let mut still_none = offer(
            &PIXEL_FORMATS,
            &ModifierChoice::All,
            false,
            Some(&memory_node),
        );
        still_none.note_reread(100);
        let note = still_none.modifiers.note.unwrap();
        assert!(note.contains("listed none when its formats were read again 100 ms later"));
        assert!(note.contains("no DMA-BUF format was offered"));

        let late = [
            video_format(8, &[]),
            video_format(8, &[0x0100_0000_0000_0009]),
        ];
        let mut found = offer(&PIXEL_FORMATS, &ModifierChoice::All, false, Some(&late));
        found.note_reread(100);
        let note = found.modifiers.note.unwrap();
        assert!(note.contains("listed them when they were read again 100 ms later"));
        assert_eq!(found.modifiers.by_format.len(), 1);
    }

    #[test]
    fn any_size_and_any_frame_rate_is_accepted() {
        for format in accepted_formats() {
            let parsed = parse(&format);
            let size = property(&parsed, "size").unwrap();
            assert_eq!(
                size.at(&["value", "choice", "name"])
                    .and_then(Native::as_str),
                Some("Range")
            );
            let sizes = size
                .at(&["value", "values"])
                .and_then(Native::as_list)
                .unwrap();
            assert_eq!(sizes.len(), 3);
            assert_eq!(sizes[1].get("width").and_then(Native::as_u64), Some(1));
            assert_eq!(sizes[2].get("height").and_then(Native::as_u64), Some(16384));

            // 0/1: A variable frame rate.
            let framerate = property(&parsed, "framerate").unwrap();
            assert_eq!(
                framerate.at(&["value", "num"]).and_then(Native::as_u64),
                Some(0)
            );
            let highest = property(&parsed, "maxFramerate").unwrap();
            let rates = highest
                .at(&["value", "values"])
                .and_then(Native::as_list)
                .unwrap();
            assert_eq!(rates.len(), 3);
            assert_eq!(rates[2].get("num").and_then(Native::as_u64), Some(1000));
            assert_eq!(rates[2].get("denom").and_then(Native::as_u64), Some(1));
        }
    }

    #[test]
    fn the_answer_to_a_format_takes_all_three_kinds_of_memory_and_asks_for_five_metadata_blocks() {
        let asked: Vec<Native> = buffer_requirements().iter().map(|pod| parse(pod)).collect();
        assert_eq!(asked.len(), 6);

        let buffers = &asked[0];
        assert_eq!(
            buffers
                .at(&["object_type", "name"])
                .and_then(Native::as_str),
            Some("ParamBuffers")
        );
        assert_eq!(
            buffers.at(&["object_id", "name"]).and_then(Native::as_str),
            Some("Buffers")
        );
        let data_type = property(buffers, "dataType").unwrap();
        assert_eq!(
            data_type
                .at(&["value", "choice", "name"])
                .and_then(Native::as_str),
            Some("Flags")
        );
        // MemPtr is 1, MemFd 2 and DmaBuf 3, each as its bit.
        assert!(matches!(
            data_type.at(&["value", "values"]).and_then(Native::as_list),
            Some([Native::I32(14)])
        ));

        let metas: Vec<(&str, &Native)> = asked[1..]
            .iter()
            .map(|meta| {
                assert_eq!(
                    meta.at(&["object_type", "name"]).and_then(Native::as_str),
                    Some("ParamMeta")
                );
                assert_eq!(
                    meta.at(&["object_id", "name"]).and_then(Native::as_str),
                    Some("Meta")
                );
                (
                    name_at(meta, "type", &["value", "name"]).unwrap(),
                    property(meta, "size").unwrap().get("value").unwrap(),
                )
            })
            .collect();
        let names: Vec<&str> = metas.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "Header",
                "VideoCrop",
                "VideoDamage",
                "Cursor",
                "VideoTransform"
            ]
        );
        assert!(matches!(metas[0].1, Native::I32(32)));
        assert!(matches!(metas[1].1, Native::I32(16)));
        assert!(matches!(metas[4].1, Native::I32(4)));

        // Up to sixteen damage regions, and a cursor bitmap of up to 1024
        // pixels a side.
        let damage = metas[2].1.get("values").and_then(Native::as_list).unwrap();
        assert!(matches!(
            damage,
            [Native::I32(256), Native::I32(16), Native::I32(256)]
        ));
        let cursor = metas[3].1.get("values").and_then(Native::as_list).unwrap();
        assert!(matches!(
            cursor,
            [Native::I32(16_432), Native::I32(52), Native::I32(4_194_352)]
        ));
    }

    #[test]
    fn every_parameter_is_one_whole_pod_padded_to_eight_bytes() {
        for pod in accepted_formats().iter().chain(&buffer_requirements()) {
            assert_eq!(pod.len() % 8, 0);
            let body = u32::from_ne_bytes(pod[..4].try_into().unwrap()) as usize;
            assert_eq!(pod.len(), 8 + body.div_ceil(8) * 8);
        }
    }
}
