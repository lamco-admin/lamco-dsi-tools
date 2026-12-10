//! A DMA-BUF client buffer of ext-image-copy-capture-v1, the pure half:
//! Which of the formats a session offers it is made in, with which
//! modifiers, and what its records hold.
//!
//! A session names its buffer constraints in events, the dissector records
//! each of them as it came (`shm_format`, `dmabuf_device`, `dmabuf_format`),
//! and with `--buffers dmabuf` the instrument makes its buffer from them. The
//! format is the one the shared-memory route would take, so that a capture of
//! each kind copies the same pixels: That format, when the session offers it
//! as a DMA-BUF too, and otherwise the first of its shared-memory formats it
//! offers as a DMA-BUF. A session that offers none of them as a DMA-BUF gets
//! no buffer, and the capture says so: The instrument never falls back to
//! shared memory on its own. The modifiers are exactly those the session
//! offered for the format, all of them, and the one libgbm chose is read back
//! from the buffer. A modifier is recorded as its number, described by
//! `drm_modifier`, and never by a vendor's name for a layout.

use wayland_client::protocol::wl_shm;

use super::drm_modifier;
use crate::record::Native;
use crate::transport::Fault;
use crate::transport::render_node;

/// One `dmabuf_format` event: A format, as a DRM fourcc, and the modifiers
/// the session offers it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offered {
    pub fourcc: u32,
    pub modifiers: Vec<u64>,
}

/// The DRM fourcc of a `wl_shm` format. The protocol gives every format the
/// DRM code but the first two, which it numbers 0 and 1 (`wayland.xml`):
/// `argb8888` is DRM's `AR24` and `xrgb8888` its `XR24`.
pub(crate) fn shm_fourcc(format: wl_shm::Format) -> u32 {
    match format {
        wl_shm::Format::Argb8888 => u32::from_le_bytes(*b"AR24"),
        wl_shm::Format::Xrgb8888 => u32::from_le_bytes(*b"XR24"),
        other => u32::from(other),
    }
}

/// A fourcc as its four characters, which is how DRM writes one, or in
/// hexadecimal when they are not all printable.
pub(crate) fn fourcc_code(fourcc: u32) -> String {
    let bytes = fourcc.to_le_bytes();
    if bytes
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        bytes.iter().map(|byte| char::from(*byte)).collect()
    } else {
        format!("{fourcc:#010x}")
    }
}

/// The shared-memory format a session's buffer is made in: `preferred` when
/// the session offers it, and otherwise the first it offered.
pub(crate) fn shm_choice(
    offered: &[wl_shm::Format],
    preferred: wl_shm::Format,
) -> Option<wl_shm::Format> {
    if offered.contains(&preferred) {
        Some(preferred)
    } else {
        offered.first().copied()
    }
}

/// The format a DMA-BUF is made in, with the modifiers it is allocated with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FormatChosen {
    /// The same pixels as a `wl_shm` format, which is what the marker reader
    /// and the record of a shared-memory buffer name them by.
    pub shm_format: wl_shm::Format,
    pub fourcc: u32,
    /// Every modifier the session offered for the format, in its order.
    pub modifiers: Vec<u64>,
    pub because: String,
}

/// The modifiers the session offered with `fourcc`, from every event that
/// named it, each once.
fn modifiers_for(fourcc: u32, offered: &[Offered]) -> Vec<u64> {
    let mut modifiers: Vec<u64> = Vec::new();
    for modifier in offered
        .iter()
        .filter(|format| format.fourcc == fourcc)
        .flat_map(|format| format.modifiers.iter())
    {
        if !modifiers.contains(modifier) {
            modifiers.push(*modifier);
        }
    }
    modifiers
}

fn shm_name(format: wl_shm::Format) -> String {
    format!("{format:?} (DRM {})", fourcc_code(shm_fourcc(format)))
}

/// Choose the format of a DMA-BUF from what a session offered, or say why
/// there is none to make it in.
pub(crate) fn choose_format(
    shm_offered: &[wl_shm::Format],
    preferred: wl_shm::Format,
    dmabuf_offered: &[Offered],
) -> Result<FormatChosen, Fault> {
    let chosen = |format: wl_shm::Format, because: String| {
        let fourcc = shm_fourcc(format);
        let modifiers = modifiers_for(fourcc, dmabuf_offered);
        (!modifiers.is_empty()).then_some(FormatChosen {
            shm_format: format,
            fourcc,
            modifiers,
            because,
        })
    };
    let shm_route_takes = shm_choice(shm_offered, preferred);
    if let Some(found) = shm_route_takes.and_then(|format| {
        chosen(
            format,
            format!(
                "the format the shared-memory route takes, {}, which the session also offers as \
                 a DMA-BUF",
                shm_name(format)
            ),
        )
    }) {
        return Ok(found);
    }
    if let Some(found) = shm_offered.iter().find_map(|format| {
        chosen(
            *format,
            format!(
                "the session offers the format the shared-memory route takes, {}, as no DMA-BUF; \
                 {} is the first of its shared-memory formats it offers as a DMA-BUF too",
                shm_route_takes.map_or_else(|| "none".to_owned(), shm_name),
                shm_name(*format)
            ),
        )
    }) {
        return Ok(found);
    }
    // No format is offered both ways, as labwc 0.20.3 on a display with no 3D
    // offers shared memory only as Xbgr8888 and DMA-BUFs only as XR24 and
    // AR24. A client that wants a DMA-BUF takes a format the session offers
    // as one, so the first of the four 8-bit formats the marker reader knows
    // is taken, and the record says its channels are in another order than
    // those of the shared-memory route.
    if let Some(found) = dmabuf_offered.iter().find_map(|offered| {
        let format = reads_as(offered.fourcc)?;
        chosen(
            format,
            format!(
                "the session offers no shared-memory format ({}) as a DMA-BUF; {} is the first \
                 format it offers as a DMA-BUF of the four 8-bit RGB formats this tool reads, so \
                 this buffer's channels are in another order than those of the shared-memory \
                 route's",
                listed(
                    &shm_offered
                        .iter()
                        .map(|format| shm_name(*format))
                        .collect::<Vec<_>>()
                ),
                shm_name(format)
            ),
        )
    }) {
        return Ok(found);
    }
    Err(Fault::not_available(format!(
        "the session offers as a DMA-BUF no format of the four 8-bit RGB formats this tool reads \
         (offered in shared memory: {}; as a DMA-BUF: {})",
        listed(
            &shm_offered
                .iter()
                .map(|format| shm_name(*format))
                .collect::<Vec<_>>()
        ),
        listed(
            &dmabuf_offered
                .iter()
                .map(|format| fourcc_code(format.fourcc))
                .collect::<Vec<_>>()
        )
    )))
}

fn listed(names: &[String]) -> String {
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

/// The `wl_shm` format whose pixels a DMA-BUF in `fourcc` has, for the four
/// 8-bit RGB formats the marker reader knows by name, and none for any other.
fn reads_as(fourcc: u32) -> Option<wl_shm::Format> {
    [
        wl_shm::Format::Xrgb8888,
        wl_shm::Format::Argb8888,
        wl_shm::Format::Xbgr8888,
        wl_shm::Format::Abgr8888,
    ]
    .into_iter()
    .find(|format| shm_fourcc(*format) == fourcc)
}

/// A DMA-BUF the instrument made and the compositor took, as its
/// `create_buffer` record describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Made {
    pub width: u32,
    pub height: u32,
    pub format: FormatChosen,
    /// The device number the session named.
    pub device: u64,
    pub render_node: String,
    pub render_node_found: String,
    /// libgbm's name for its backend on the node.
    pub gbm_backend: String,
    pub modifier: u64,
    /// `modifiers` or `implicit`: Whether libgbm was given the modifiers
    /// offered, or asked with none because the implicit one was all there was.
    pub allocated_with: &'static str,
    /// What libgbm says of the modifier of a buffer allocated with none.
    pub modifier_libgbm_reported: Option<u64>,
    /// Each plane's offset and stride, in plane order.
    pub planes: Vec<(u32, u32)>,
    /// The version `zwp_linux_dmabuf_v1` was bound at.
    pub linux_dmabuf_version: u32,
}

/// The members of a DMA-BUF's `create_buffer` record, after `buffer_kind`.
/// `stride` and `format` are what a shared-memory buffer's record has under
/// those names: The first plane's stride, and the format's `wl_shm` name.
pub(crate) fn made_fields(made: &Made) -> Vec<(String, Native)> {
    let field = |key: &str, value: Native| (key.to_owned(), value);
    let planes = made
        .planes
        .iter()
        .enumerate()
        .map(|(plane, (offset, stride))| {
            Native::Map(vec![
                field("plane", Native::U32(plane as u32)),
                field("offset", Native::U32(*offset)),
                field("stride", Native::U32(*stride)),
            ])
        })
        .collect();
    let mut fields = vec![
        field("width", Native::U32(made.width)),
        field("height", Native::U32(made.height)),
        field(
            "stride",
            Native::U32(made.planes.first().map_or(0, |(_, stride)| *stride)),
        ),
        field(
            "format",
            Native::Str(format!("{:?}", made.format.shm_format)),
        ),
        field(
            "drm_format",
            Native::Map(vec![
                field("fourcc", Native::U32(made.format.fourcc)),
                field("code", Native::Str(fourcc_code(made.format.fourcc))),
            ]),
        ),
        field(
            "format_chosen_because",
            Native::Str(made.format.because.clone()),
        ),
        field(
            "modifiers_offered",
            Native::List(
                made.format
                    .modifiers
                    .iter()
                    .copied()
                    .map(Native::U64)
                    .collect(),
            ),
        ),
        field("modifier", drm_modifier::describe(made.modifier)),
        field(
            "allocated_with",
            Native::Str(made.allocated_with.to_owned()),
        ),
        field("planes", Native::List(planes)),
        field("device", Native::U64(made.device)),
        field("device_major", Native::U32(render_node::major(made.device))),
        field("device_minor", Native::U32(render_node::minor(made.device))),
        field("render_node", Native::Str(made.render_node.clone())),
        field(
            "render_node_found",
            Native::Str(made.render_node_found.clone()),
        ),
        field("gbm_backend", Native::Str(made.gbm_backend.clone())),
        field(
            "linux_dmabuf_version",
            Native::U32(made.linux_dmabuf_version),
        ),
    ];
    if let Some(reported) = made.modifier_libgbm_reported {
        fields.push(field(
            "modifier_libgbm_reported",
            drm_modifier::describe(reported),
        ));
    }
    fields
}

/// The step at which a buffer was not made, as `buffer_not_made` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// `zwp_linux_dmabuf_v1` could not be bound.
    LinuxDmabuf,
    /// The session named no device, or one that could not be read.
    Device,
    /// No format is offered both in shared memory and as a DMA-BUF.
    Format,
    /// No render node has the device's number.
    RenderNode,
    /// The node could not be opened, or libgbm made no device on it.
    GbmDevice,
    /// libgbm allocated or exported nothing.
    Allocation,
    /// The compositor answered the buffer with `failed`, or with a protocol
    /// error.
    Compositor,
}

impl Step {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::LinuxDmabuf => "linux_dmabuf",
            Self::Device => "device",
            Self::Format => "format",
            Self::RenderNode => "render_node",
            Self::GbmDevice => "gbm_device",
            Self::Allocation => "allocation",
            Self::Compositor => "compositor",
        }
    }
}

/// The members of a `buffer_not_made` record: Which step it ended at, the
/// fault's kind and its words, and what was known by then.
pub(crate) fn not_made_fields(
    step: Step,
    fault: &Fault,
    known: Vec<(String, Native)>,
) -> Vec<(String, Native)> {
    let mut fields = vec![
        ("step".to_owned(), Native::Str(step.name().to_owned())),
        (
            "fault_kind".to_owned(),
            Native::Str(
                serde_json::to_value(fault.kind)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default(),
            ),
        ),
        ("reason".to_owned(), Native::Str(fault.message.clone())),
    ];
    fields.extend(known);
    fields
}

/// What the statement of pixel reading says the buffers are read from, on a
/// route whose buffers are DMA-BUFs.
pub(crate) fn statement_memory(map_allowed: bool) -> &'static str {
    if map_allowed {
        "a DMA-BUF the instrument allocated through libgbm, read through libgbm's own read-only \
         mapping (gbm_bo_map), which gives linear rows whatever the buffer's modifier, and \
         copied out of it"
    } else {
        "a DMA-BUF the instrument allocated through libgbm, which --no-dmabuf-map leaves unread"
    }
}

/// The memory one buffer's pixels were in, in words, for its reading.
pub(crate) fn memory_of(render_node: &str, modifier: u64, mapped_by_libgbm: bool) -> String {
    format!(
        "DMA-BUF allocated through libgbm on {render_node}, modifier {}; {}",
        drm_modifier::in_words(modifier),
        if mapped_by_libgbm {
            "mapped read-only through libgbm (gbm_bo_map) and its rows copied out"
        } else {
            "not mapped"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::FaultKind;

    const XR24: u32 = u32::from_le_bytes(*b"XR24");
    const AR24: u32 = u32::from_le_bytes(*b"AR24");
    const AB24: u32 = u32::from_le_bytes(*b"AB24");
    const TILED: u64 = 0x0100_0000_0000_0002;

    fn offered(fourcc: u32, modifiers: &[u64]) -> Offered {
        Offered {
            fourcc,
            modifiers: modifiers.to_vec(),
        }
    }

    #[test]
    fn a_shm_format_is_its_drm_code_and_the_first_two_are_named_apart() {
        assert_eq!(shm_fourcc(wl_shm::Format::Xrgb8888), XR24);
        assert_eq!(shm_fourcc(wl_shm::Format::Argb8888), AR24);
        assert_eq!(shm_fourcc(wl_shm::Format::Abgr8888), AB24);
        assert_eq!(fourcc_code(XR24), "XR24");
        assert_eq!(fourcc_code(u32::from_le_bytes(*b"R8  ")), "R8  ");
        assert_eq!(fourcc_code(1), "0x00000001");
    }

    #[test]
    fn the_format_the_shm_route_takes_is_chosen_with_every_modifier_offered_for_it() {
        let chosen = choose_format(
            &[wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888],
            wl_shm::Format::Xrgb8888,
            &[
                offered(AR24, &[drm_modifier::LINEAR]),
                offered(XR24, &[TILED, drm_modifier::LINEAR]),
                // A second event for the same format adds what the first did
                // not name, and repeats nothing.
                offered(XR24, &[drm_modifier::LINEAR, drm_modifier::INVALID]),
            ],
        )
        .unwrap();
        assert_eq!(chosen.shm_format, wl_shm::Format::Xrgb8888);
        assert_eq!(chosen.fourcc, XR24);
        assert_eq!(
            chosen.modifiers,
            [TILED, drm_modifier::LINEAR, drm_modifier::INVALID]
        );
        assert!(
            chosen
                .because
                .starts_with("the format the shared-memory route takes, Xrgb8888 (DRM XR24)"),
            "{}",
            chosen.because
        );
    }

    #[test]
    fn another_shm_format_is_taken_only_when_the_preferred_one_is_no_dmabuf() {
        let chosen = choose_format(
            &[wl_shm::Format::Xrgb8888, wl_shm::Format::Abgr8888],
            wl_shm::Format::Xrgb8888,
            &[offered(AB24, &[drm_modifier::LINEAR])],
        )
        .unwrap();
        assert_eq!(chosen.shm_format, wl_shm::Format::Abgr8888);
        assert_eq!(chosen.modifiers, [drm_modifier::LINEAR]);
        assert!(
            chosen
                .because
                .contains("Xrgb8888 (DRM XR24), as no DMA-BUF")
                && chosen.because.contains("Abgr8888 (DRM AB24) is the first"),
            "{}",
            chosen.because
        );
        let none = choose_format(&[], wl_shm::Format::Xrgb8888, &[]).unwrap_err();
        assert_eq!(none.kind, FaultKind::NotAvailable);
        assert!(
            none.message
                .contains("(offered in shared memory: none; as a DMA-BUF: none)"),
            "{}",
            none.message
        );
    }

    #[test]
    fn a_format_offered_only_as_a_dmabuf_is_taken_when_none_is_offered_both_ways() {
        // labwc 0.20.3 on a display with no 3D, 2026-12-04: Shared memory as
        // Xbgr8888 alone, DMA-BUFs as XR24 and AR24.
        let ar24 = u32::from_le_bytes(*b"AR24");
        let chosen = choose_format(
            &[wl_shm::Format::Xbgr8888],
            wl_shm::Format::Xrgb8888,
            &[
                offered(XR24, &[drm_modifier::INVALID]),
                offered(ar24, &[drm_modifier::INVALID]),
            ],
        )
        .unwrap();
        assert_eq!(chosen.shm_format, wl_shm::Format::Xrgb8888);
        assert_eq!(chosen.fourcc, XR24);
        assert_eq!(chosen.modifiers, [drm_modifier::INVALID]);
        assert!(
            chosen
                .because
                .contains("no shared-memory format (Xbgr8888 (DRM XB24))")
                && chosen.because.contains("Xrgb8888 (DRM XR24) is the first")
                && chosen.because.contains("another order"),
            "{}",
            chosen.because
        );
    }

    #[test]
    fn a_dmabuf_format_the_marker_reader_does_not_know_is_not_taken() {
        let nv12 = u32::from_le_bytes(*b"NV12");
        let fault = choose_format(
            &[wl_shm::Format::Xbgr8888],
            wl_shm::Format::Xrgb8888,
            &[offered(nv12, &[drm_modifier::LINEAR])],
        )
        .unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(
            fault.message.contains("as a DMA-BUF: NV12"),
            "{}",
            fault.message
        );
    }

    #[test]
    fn the_record_of_a_dmabuf_names_its_format_modifier_device_and_planes_by_number() {
        let made = Made {
            width: 1920,
            height: 1080,
            format: FormatChosen {
                shm_format: wl_shm::Format::Xrgb8888,
                fourcc: XR24,
                modifiers: vec![TILED, drm_modifier::LINEAR],
                because: "asked".to_owned(),
            },
            device: (226 << 8) | 128,
            render_node: "/dev/dri/renderD128".to_owned(),
            render_node_found: "by number".to_owned(),
            gbm_backend: "drm".to_owned(),
            modifier: drm_modifier::LINEAR,
            allocated_with: "modifiers",
            modifier_libgbm_reported: None,
            planes: vec![(0, 7680)],
            linux_dmabuf_version: 4,
        };
        let fields = Native::Map(made_fields(&made));
        let number = |key: &str| fields.get(key).and_then(Native::as_u64);
        assert_eq!(number("stride"), Some(7680));
        assert_eq!(number("device_major"), Some(226));
        assert_eq!(number("device_minor"), Some(128));
        assert_eq!(
            fields.get("format").and_then(Native::as_str),
            Some("Xrgb8888")
        );
        assert_eq!(
            fields.at(&["drm_format", "code"]).and_then(Native::as_str),
            Some("XR24")
        );
        assert_eq!(
            fields.at(&["modifier", "raw"]).and_then(Native::as_u64),
            Some(0)
        );
        assert_eq!(
            fields.at(&["modifier", "name"]).and_then(Native::as_str),
            Some("DRM_FORMAT_MOD_LINEAR")
        );
        let offered: Vec<u64> = fields
            .get("modifiers_offered")
            .and_then(Native::as_list)
            .unwrap()
            .iter()
            .filter_map(Native::as_u64)
            .collect();
        assert_eq!(offered, [TILED, drm_modifier::LINEAR]);
        let planes = fields.get("planes").and_then(Native::as_list).unwrap();
        assert_eq!(planes.len(), 1);
        assert_eq!(planes[0].get("stride").and_then(Native::as_u64), Some(7680));
        assert_eq!(planes[0].get("offset").and_then(Native::as_u64), Some(0));
        // A modifier that is a vendor's is its number and its vendor byte:
        // No name of a layout is written.
        let tiled = drm_modifier::describe(TILED);
        assert!(tiled.get("name").is_none());
        assert_eq!(
            tiled.get("hex").and_then(Native::as_str),
            Some("0x100000000000002")
        );
    }

    #[test]
    fn a_buffer_not_made_says_the_step_and_the_faults_kind_and_words() {
        let fault = Fault::refused("the compositor answered failed");
        let fields = Native::Map(not_made_fields(
            Step::Compositor,
            &fault,
            vec![(
                "render_node".to_owned(),
                Native::Str("/dev/dri/renderD128".to_owned()),
            )],
        ));
        assert_eq!(
            fields.get("step").and_then(Native::as_str),
            Some("compositor")
        );
        assert_eq!(
            fields.get("fault_kind").and_then(Native::as_str),
            Some("refused")
        );
        assert_eq!(
            fields.get("reason").and_then(Native::as_str),
            Some("the compositor answered failed")
        );
        assert!(fields.get("render_node").is_some());
        let not_there = Native::Map(not_made_fields(
            Step::RenderNode,
            &Fault::not_available("no node"),
            Vec::new(),
        ));
        assert_eq!(
            not_there.get("fault_kind").and_then(Native::as_str),
            Some("not_available")
        );
    }

    #[test]
    fn the_memory_a_reading_was_made_in_names_the_node_and_the_modifier() {
        let read = memory_of("/dev/dri/renderD128", drm_modifier::LINEAR, true);
        assert!(read.contains("renderD128, modifier 0x0 (DRM_FORMAT_MOD_LINEAR); mapped"));
        assert!(read.ends_with("through libgbm (gbm_bo_map) and its rows copied out"));
        // A tiled buffer is read the same way: libgbm's mapping is linear.
        assert!(
            memory_of("/dev/dri/renderD128", TILED, true)
                .ends_with("through libgbm (gbm_bo_map) and its rows copied out")
        );
        assert!(memory_of("/dev/dri/renderD128", TILED, false).ends_with("not mapped"));
        assert!(statement_memory(false).contains("--no-dmabuf-map"));
        assert!(statement_memory(true).contains("whatever the buffer's modifier"));
        assert!(!statement_memory(true).contains("helper"));
    }
}
