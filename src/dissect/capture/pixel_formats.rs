//! The pixel formats a screen cast's consumer offers, and the order it
//! prefers them in: What `--pixel-formats` says.
//!
//! This is the one part of the offer that a command line names, and it is
//! read in every build that has the capture commands; the parameters that are
//! sent are `stream_offer`, which the `PipeWire` client sends and so is in a
//! build with that client only.

/// The pixel formats offered, in order of preference, as `enum
/// spa_video_format`: `BGRx`, `BGRA`, `RGBx`, `RGBA`. They are the four
/// 8-bit formats GNOME and KDE screen casts are produced in.
pub(crate) const PIXEL_FORMATS: [u32; 4] = [8, 12, 7, 11];

/// The 8-bit RGB pixel formats a command may name, by SPA's own names, with
/// their numbers in `enum spa_video_format`.
const NAMED_PIXEL_FORMATS: [(&str, u32); 8] = [
    ("RGBx", 7),
    ("BGRx", 8),
    ("xRGB", 9),
    ("xBGR", 10),
    ("RGBA", 11),
    ("BGRA", 12),
    ("ARGB", 13),
    ("ABGR", 14),
];

/// The pixel formats a consumer offers, in the order it prefers them: What
/// `--pixel-formats` says. The producer picks among the formats both sides
/// name, and some pick the consumer's first, so the order is part of the
/// offer. Left alone it is [`PIXEL_FORMATS`], and the offer is then what it
/// was before the command could say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PixelFormats(Vec<u32>);

impl Default for PixelFormats {
    fn default() -> Self {
        Self(PIXEL_FORMATS.to_vec())
    }
}

impl PixelFormats {
    #[cfg_attr(
        not(any(test, feature = "pipewire")),
        expect(
            dead_code,
            reason = "read where the stream is offered, in a build with the pipewire feature"
        )
    )]
    pub(crate) fn ids(&self) -> &[u32] {
        &self.0
    }

    pub(crate) fn is_default(&self) -> bool {
        self.0 == PIXEL_FORMATS
    }
}

impl std::str::FromStr for PixelFormats {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut listed: Vec<u32> = Vec::new();
        for word in text.split(',').map(str::trim) {
            let known = NAMED_PIXEL_FORMATS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(word))
                .map(|(_, id)| *id)
                .ok_or_else(|| {
                    format!(
                        "`{word}` is not a pixel format this offers: Name one or more of {}, \
                         separated by commas, the one preferred first",
                        NAMED_PIXEL_FORMATS
                            .iter()
                            .map(|(name, _)| *name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            if !listed.contains(&known) {
                listed.push(known);
            }
        }
        Ok(Self(listed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pixel_formats_are_named_as_spa_names_them_in_the_order_given() {
        let named: PixelFormats = "RGBx,BGRx".parse().unwrap();
        assert_eq!(named.ids(), [7, 8]);
        assert!(!named.is_default());
        // Case is not told, a repeat is one, and a space is nothing.
        let again: PixelFormats = " bgrx , RGBX,bgrx".parse().unwrap();
        assert_eq!(again.ids(), [8, 7]);
        // The others of the eight 8-bit RGB formats are there too.
        let all: PixelFormats = "xRGB,xBGR,ARGB,ABGR".parse().unwrap();
        assert_eq!(all.ids(), [9, 10, 13, 14]);
        assert_eq!(PixelFormats::default().ids(), PIXEL_FORMATS);
        assert!(PixelFormats::default().is_default());

        let unknown = "BGRx,NV12".parse::<PixelFormats>().unwrap_err();
        assert!(
            unknown.contains("NV12") && unknown.contains("RGBx"),
            "{unknown}"
        );
        assert!("".parse::<PixelFormats>().is_err());
        assert!("BGRx,,RGBx".parse::<PixelFormats>().is_err());
    }
}
