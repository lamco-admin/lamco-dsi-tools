//! DRM format modifiers: Which ones a screen cast's consumer offers, and
//! what a modifier's number says of it.
//!
//! A modifier names how a DMA-BUF's pixels are laid out in its memory. It is
//! 64 bits: A vendor in the top eight and the vendor's own value in the
//! other 56 (`fourcc_mod_code` in the kernel's `drm_fourcc.h`). The number is
//! all a capture holds, so that is what is described here: The vendor byte
//! with its name where the kernel's header names it, and the value. Two
//! modifiers are named, the two every driver shares: `DRM_FORMAT_MOD_LINEAR`,
//! rows of pixels one after the other, and `DRM_FORMAT_MOD_INVALID`, which a
//! producer sends for a layout it does not name. A vendor's own layouts are
//! not named: Their names are the vendor's, and a table of them here would
//! be a table to keep true.
//!
//! The instrument imports no buffer, so it has no modifier of its own to
//! prefer, and a modifier it could not import is as good an observation as
//! any: What the compositor picks from an offer is the thing recorded.
//! [`ModifierChoice`] is what a command was asked to offer, and
//! [`ModifiersOffered`] what was then sent, for the record of the connection.

use crate::record::Native;

/// `DRM_FORMAT_MOD_LINEAR`.
pub(crate) const LINEAR: u64 = 0;
/// `DRM_FORMAT_MOD_INVALID`: The layout is implicit, the driver's own.
pub(crate) const INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// `DRM_FORMAT_MOD_VENDOR_*`, as `drm_fourcc.h` numbers them.
const VENDORS: &[(u32, &str)] = &[
    (0x00, "NONE"),
    (0x01, "INTEL"),
    (0x02, "AMD"),
    (0x03, "NVIDIA"),
    (0x04, "SAMSUNG"),
    (0x05, "QCOM"),
    (0x06, "VIVANTE"),
    (0x07, "BROADCOM"),
    (0x08, "ARM"),
    (0x09, "ALLWINNER"),
    (0x0a, "AMLOGIC"),
    (0x0b, "MTK"),
    (0x0c, "APPLE"),
];

/// The two modifiers that have a name on every driver.
fn name_of(modifier: u64) -> Option<&'static str> {
    match modifier {
        LINEAR => Some("DRM_FORMAT_MOD_LINEAR"),
        INVALID => Some("DRM_FORMAT_MOD_INVALID"),
        _ => None,
    }
}

/// A modifier as text: Its number in hexadecimal, with its name when it is
/// one of the two that have one.
pub(crate) fn in_words(modifier: u64) -> String {
    match name_of(modifier) {
        Some(name) => format!("{modifier:#x} ({name})"),
        None => format!("{modifier:#x}"),
    }
}

/// What a stream's format says of its modifier, for deciding whether a
/// DMA-BUF's memory is rows of pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Layout {
    /// The format names no modifier, or the implicit one: The layout is the
    /// driver's own and nothing here says what it is.
    NotNamed,
    /// `DRM_FORMAT_MOD_LINEAR`.
    Linear,
    /// Fixed on a modifier that is not the linear one.
    Other(u64),
    /// Still a choice among several.
    Open(Vec<u64>),
}

impl Layout {
    /// The layout a parsed `Format` object names.
    pub(crate) fn of(format: &Native) -> Self {
        match listed_in(format) {
            None => Self::NotNamed,
            Some((listed, true)) => match listed.first() {
                None | Some(&INVALID) => Self::NotNamed,
                Some(&LINEAR) => Self::Linear,
                Some(other) => Self::Other(*other),
            },
            Some((listed, false)) => Self::Open(listed),
        }
    }

    /// Why a DMA-BUF of this layout is never read as pixels, or nothing
    /// when it may be: A layout that is not the linear one is not rows of
    /// pixels one after the other, and reading it as such would be reading
    /// something else.
    pub(crate) fn why_not_rows(&self) -> Option<String> {
        match self {
            Self::NotNamed | Self::Linear => None,
            Self::Other(modifier) => Some(format!(
                "modifier {} is not linear, and only a buffer whose pixels are rows one after \
                 the other is read",
                in_words(*modifier)
            )),
            Self::Open(listed) => Some(format!(
                "the stream's modifier is not fixed on one value (a choice among {}), so the \
                 layout of the buffer's memory is not known",
                listed
                    .iter()
                    .map(|modifier| in_words(*modifier))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    /// The layout in words, for what a reading says of the memory it was
    /// made in.
    pub(crate) fn in_words(&self) -> String {
        match self {
            Self::NotNamed => "its format names no modifier but the implicit one, so the \
                               layout is the driver's own"
                .to_owned(),
            Self::Linear => format!("modifier {}", in_words(LINEAR)),
            Self::Other(modifier) => format!("modifier {}", in_words(*modifier)),
            Self::Open(_) => "its modifier is not fixed on one value".to_owned(),
        }
    }
}

/// A modifier as a record holds it: The number, the same in hexadecimal,
/// the vendor byte with its name where the kernel names it, the vendor's
/// value, and the modifier's name for the two that have one.
pub(crate) fn describe(modifier: u64) -> Native {
    let mut fields = vec![
        ("raw".to_owned(), Native::U64(modifier)),
        ("hex".to_owned(), Native::Str(format!("{modifier:#x}"))),
        (
            "vendor".to_owned(),
            Native::enumerated((modifier >> 56) as u32, VENDORS),
        ),
        ("value".to_owned(), Native::U64(modifier & INVALID)),
    ];
    if let Some(name) = name_of(modifier) {
        fields.push(("name".to_owned(), Native::Str(name.to_owned())));
    }
    Native::Map(fields)
}

fn described(modifiers: &[u64]) -> Native {
    Native::List(modifiers.iter().copied().map(describe).collect())
}

/// Which modifiers a command offers with its DMA-BUF formats.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum ModifierChoice {
    /// The two that need no knowledge of a graphics stack: The implicit
    /// modifier and the linear one. What every capture before the option
    /// offered.
    #[default]
    Auto,
    /// The linear modifier alone.
    Linear,
    /// Every modifier the stream's node lists, read from the node first.
    All,
    /// Exactly these.
    Listed(Vec<u64>),
}

impl ModifierChoice {
    /// The word a record holds for what was asked.
    pub(crate) fn word(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Linear => "linear",
            Self::All => "all",
            Self::Listed(_) => "list",
        }
    }
}

/// One modifier of a list: A number, in hexadecimal with `0x` or in decimal,
/// or one of the two names.
fn one_modifier(word: &str) -> Result<u64, String> {
    let parsed = match word {
        "linear" => return Ok(LINEAR),
        "invalid" => return Ok(INVALID),
        _ => match word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")) {
            Some(hex) => u64::from_str_radix(hex, 16),
            None => word.parse(),
        },
    };
    parsed.map_err(|_| {
        format!(
            "'{word}' is no modifier: Give auto, linear, all, or a list of modifiers separated \
             by commas, each a number (0x100000000000009 or 72057594037927945) or one of \
             linear and invalid"
        )
    })
}

impl std::str::FromStr for ModifierChoice {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "auto" => return Ok(Self::Auto),
            "linear" => return Ok(Self::Linear),
            "all" => return Ok(Self::All),
            _ => {}
        }
        let mut listed: Vec<u64> = Vec::new();
        for word in text.split(',').map(str::trim) {
            let modifier = one_modifier(word)?;
            if !listed.contains(&modifier) {
                listed.push(modifier);
            }
        }
        Ok(Self::Listed(listed))
    }
}

/// What a connection offered of modifiers, for its record.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ModifiersOffered {
    pub asked: ModifierChoice,
    /// Each pixel format that was offered as a DMA-BUF, as `enum
    /// spa_video_format`, with the modifiers offered for it in the order
    /// sent. The first is the default of the choice.
    pub by_format: Vec<(u32, Vec<u64>)>,
    /// Why what was offered is not what was asked for, when it is not.
    pub note: Option<String>,
}

impl ModifiersOffered {
    /// The value under `modifiers` in the record of the connection.
    /// `format_name` gives SPA's name for a pixel format.
    pub(crate) fn to_native(&self, format_name: fn(u32) -> Option<&'static str>) -> Native {
        let mut fields = vec![(
            "asked".to_owned(),
            Native::Str(self.asked.word().to_owned()),
        )];
        if let ModifierChoice::Listed(listed) = &self.asked {
            fields.push(("asked_list".to_owned(), described(listed)));
        }
        fields.push((
            "offered".to_owned(),
            Native::List(
                self.by_format
                    .iter()
                    .map(|(format, modifiers)| {
                        let mut named = vec![("id".to_owned(), Native::U32(*format))];
                        if let Some(name) = format_name(*format) {
                            named.push(("name".to_owned(), Native::Str(name.to_owned())));
                        }
                        Native::Map(vec![
                            ("format".to_owned(), Native::Map(named)),
                            ("modifiers".to_owned(), described(modifiers)),
                        ])
                    })
                    .collect(),
            ),
        ));
        if let Some(note) = &self.note {
            fields.push(("note".to_owned(), Native::Str(note.clone())));
        }
        Native::Map(fields)
    }
}

/// A property of a parsed Format object, by SPA's name for its key.
fn property<'a>(format: &'a Native, key: &str) -> Option<&'a Native> {
    format
        .get("properties")?
        .as_list()?
        .iter()
        .find(|property| property.at(&["key", "name"]).and_then(Native::as_str) == Some(key))?
        .get("value")
}

/// The values a property holds, and whether it is one value or still a
/// choice among several: A bare value and a Choice of kind `None` are one
/// value, and of any other Choice every value is listed, the default it
/// begins with among them.
fn values_of(value: &Native) -> (Vec<&Native>, bool) {
    let Some(kind) = value.get("choice") else {
        return (vec![value], true);
    };
    let all: Vec<&Native> = value
        .get("values")
        .and_then(Native::as_list)
        .map(|values| values.iter().collect())
        .unwrap_or_default();
    if kind.get("raw").and_then(Native::as_u64) == Some(0) {
        (all.into_iter().take(1).collect(), true)
    } else {
        (all, false)
    }
}

/// The modifiers a parsed Format object names, each once and in the order
/// listed, and whether the property is fixed on one value. Nothing when the
/// object has no modifier property, which is a format that is not a DMA-BUF's.
pub(crate) fn listed_in(format: &Native) -> Option<(Vec<u64>, bool)> {
    let (values, fixed) = values_of(property(format, "modifier")?);
    let mut listed = Vec::new();
    for value in values {
        // SPA carries a modifier as a signed Long, and the number is the
        // same 64 bits.
        if let Native::I64(modifier) = value {
            let modifier = modifier.cast_unsigned();
            if !listed.contains(&modifier) {
                listed.push(modifier);
            }
        }
    }
    Some((listed, fixed))
}

/// The pixel formats a parsed Format object names, as `enum
/// spa_video_format`: One, or each of a choice.
pub(crate) fn pixel_formats_in(format: &Native) -> Vec<u32> {
    let Some(value) = property(format, "format") else {
        return Vec::new();
    };
    let mut formats = Vec::new();
    for named in values_of(value).0 {
        let raw = named
            .get("id")
            .and_then(Native::as_u64)
            .and_then(|raw| u32::try_from(raw).ok());
        if let Some(raw) = raw.filter(|raw| !formats.contains(raw)) {
            formats.push(raw);
        }
    }
    formats
}

/// What the record of a node's parameter adds beside the parsed parameter:
/// The modifiers it lists, described. Nothing for a parameter that lists
/// none.
pub(crate) fn listed_field(format: &Native) -> Option<Native> {
    listed_in(format).map(|(listed, _)| described(&listed))
}

/// What the record of a stream's chosen format adds beside the parsed
/// parameter: Whether the modifier is fixed on one value, and the value or
/// values. A format that reaches its consumer with the modifier still a
/// choice is one the producer has yet to fix, and a second `Format` follows
/// when it does.
pub(crate) fn chosen_field(format: &Native) -> Option<Native> {
    listed_in(format).map(|(listed, fixed)| {
        Native::Map(vec![
            ("fixated".to_owned(), Native::Bool(fixed)),
            ("values".to_owned(), described(&listed)),
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissect::capture::spa_pod::{bytes, parse};
    use crate::dissect::capture::stream_offer;

    #[test]
    fn a_modifier_is_described_by_its_vendor_byte_and_value_and_named_only_when_shared() {
        // What KWin 6.7.4 negotiated with another client on an Intel Arc.
        let tiled = describe(0x0100_0000_0000_0009);
        assert_eq!(
            tiled.get("raw").and_then(Native::as_u64),
            Some(0x0100_0000_0000_0009)
        );
        assert_eq!(
            tiled.get("hex").and_then(Native::as_str),
            Some("0x100000000000009")
        );
        assert_eq!(
            tiled.at(&["vendor", "raw"]).and_then(Native::as_u64),
            Some(1)
        );
        assert_eq!(
            tiled.at(&["vendor", "name"]).and_then(Native::as_str),
            Some("INTEL")
        );
        assert_eq!(tiled.get("value").and_then(Native::as_u64), Some(9));
        // The layout's name is the vendor's and is not made up here.
        assert!(tiled.get("name").is_none());

        let linear = describe(LINEAR);
        assert_eq!(
            linear.get("name").and_then(Native::as_str),
            Some("DRM_FORMAT_MOD_LINEAR")
        );
        assert_eq!(
            linear.at(&["vendor", "name"]).and_then(Native::as_str),
            Some("NONE")
        );
        let implicit = describe(INVALID);
        assert_eq!(
            implicit.get("name").and_then(Native::as_str),
            Some("DRM_FORMAT_MOD_INVALID")
        );
        assert_eq!(
            implicit.get("value").and_then(Native::as_u64),
            Some(INVALID)
        );

        // A vendor the header does not name keeps its number.
        let unknown = describe(0x7f00_0000_0000_0001);
        assert_eq!(
            unknown.at(&["vendor", "raw"]).and_then(Native::as_u64),
            Some(0x7f)
        );
        assert!(unknown.at(&["vendor", "name"]).is_none());
    }

    #[test]
    fn only_a_linear_or_an_unnamed_layout_may_be_read_as_rows_of_pixels() {
        let negotiated = |modifier: Option<u64>| {
            Layout::of(&parse(&bytes::negotiated_video_format(
                8,
                modifier.map(u64::cast_signed),
                (2560, 1440),
                (0, 1),
                [(60, 1), (0, 1), (60, 1)],
            )))
        };
        assert_eq!(negotiated(None), Layout::NotNamed);
        assert_eq!(negotiated(Some(INVALID)), Layout::NotNamed);
        assert_eq!(negotiated(Some(LINEAR)), Layout::Linear);
        let tiled = negotiated(Some(0x0100_0000_0000_0009));
        assert_eq!(tiled, Layout::Other(0x0100_0000_0000_0009));
        let open = Layout::of(&parse(&stream_offer::video_format(
            8,
            &[0x0100_0000_0000_0009, LINEAR],
        )));
        assert_eq!(open, Layout::Open(vec![0x0100_0000_0000_0009, LINEAR]));

        assert_eq!(Layout::NotNamed.why_not_rows(), None);
        assert_eq!(Layout::Linear.why_not_rows(), None);
        assert!(
            tiled
                .why_not_rows()
                .unwrap()
                .starts_with("modifier 0x100000000000009 is not linear")
        );
        assert!(
            open.why_not_rows()
                .unwrap()
                .contains("0x100000000000009, 0x0 (DRM_FORMAT_MOD_LINEAR)")
        );
        assert_eq!(
            Layout::Linear.in_words(),
            "modifier 0x0 (DRM_FORMAT_MOD_LINEAR)"
        );
        assert_eq!(in_words(0x0100_0000_0000_0009), "0x100000000000009");
    }

    #[test]
    fn the_option_reads_its_three_words_and_a_list_of_numbers() {
        let read = |text: &str| text.parse::<ModifierChoice>();
        assert_eq!(read("auto"), Ok(ModifierChoice::Auto));
        assert_eq!(read("linear"), Ok(ModifierChoice::Linear));
        assert_eq!(read("all"), Ok(ModifierChoice::All));
        assert_eq!(ModifierChoice::default(), ModifierChoice::Auto);
        assert_eq!(
            read("0x100000000000009, 0,invalid,0x100000000000009"),
            Ok(ModifierChoice::Listed(vec![
                0x0100_0000_0000_0009,
                0,
                INVALID
            ]))
        );
        assert_eq!(
            read("72057594037927945"),
            Ok(ModifierChoice::Listed(vec![0x0100_0000_0000_0009]))
        );
        for wrong in ["", "tiled", "0x", "1,,2", "-1", "0x1ffffffffffffffff"] {
            assert!(
                read(wrong).unwrap_err().contains("is no modifier"),
                "{wrong}"
            );
        }
        assert_eq!(read("all").unwrap().word(), "all");
        assert_eq!(read("1,2").unwrap().word(), "list");
    }

    #[test]
    fn what_was_offered_is_recorded_by_format_with_each_modifier_described() {
        let offered = ModifiersOffered {
            asked: ModifierChoice::Listed(vec![0x0100_0000_0000_0009]),
            by_format: vec![(8, vec![0x0100_0000_0000_0009]), (999, vec![LINEAR])],
            note: Some("why".to_owned()),
        };
        let native = offered.to_native(|raw| (raw == 8).then_some("BGRx"));
        assert_eq!(native.get("asked").and_then(Native::as_str), Some("list"));
        assert_eq!(
            native
                .get("asked_list")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(1)
        );
        let by_format = native.get("offered").and_then(Native::as_list).unwrap();
        assert_eq!(
            by_format[0]
                .at(&["format", "name"])
                .and_then(Native::as_str),
            Some("BGRx")
        );
        assert!(by_format[1].at(&["format", "name"]).is_none());
        assert_eq!(
            by_format[0]
                .get("modifiers")
                .and_then(Native::as_list)
                .and_then(|listed| listed[0].at(&["vendor", "name"]))
                .and_then(Native::as_str),
            Some("INTEL")
        );
        assert_eq!(native.get("note").and_then(Native::as_str), Some("why"));

        let plain = ModifiersOffered::default().to_native(|_| None);
        assert_eq!(plain.get("asked").and_then(Native::as_str), Some("auto"));
        assert!(plain.get("asked_list").is_none() && plain.get("note").is_none());
    }

    #[test]
    fn a_formats_modifiers_are_read_as_a_choice_and_as_one_fixed_value() {
        // A node's EnumFormat: An Enum choice, which is its default and then
        // each alternative, the default among them.
        let enumerated = parse(&stream_offer::video_format(
            8,
            &[0x0100_0000_0000_0009, LINEAR, INVALID],
        ));
        assert_eq!(
            listed_in(&enumerated),
            Some((vec![0x0100_0000_0000_0009, LINEAR, INVALID], false))
        );
        assert_eq!(pixel_formats_in(&enumerated), [8]);
        assert_eq!(
            listed_field(&enumerated)
                .as_ref()
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(3)
        );
        let still_open = chosen_field(&enumerated).unwrap();
        assert!(matches!(
            still_open.get("fixated"),
            Some(Native::Bool(false))
        ));

        // A chosen Format: A Choice of kind None, whose first value is it.
        let negotiated = |modifier| {
            parse(&bytes::negotiated_video_format(
                8,
                modifier,
                (2560, 1440),
                (0, 1),
                [(60, 1), (0, 1), (60, 1)],
            ))
        };
        let fixed = negotiated(Some(0x0100_0000_0000_0009));
        assert_eq!(listed_in(&fixed), Some((vec![0x0100_0000_0000_0009], true)));
        let chosen = chosen_field(&fixed).unwrap();
        assert!(matches!(chosen.get("fixated"), Some(Native::Bool(true))));
        assert_eq!(
            chosen
                .get("values")
                .and_then(Native::as_list)
                .and_then(|values| values[0].get("hex"))
                .and_then(Native::as_str),
            Some("0x100000000000009")
        );

        // A format of memory buffers names no modifier.
        let memory = negotiated(None);
        assert_eq!(listed_in(&memory), None);
        assert!(chosen_field(&memory).is_none() && listed_field(&memory).is_none());
    }
}
