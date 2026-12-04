//! A selection's content, as the instrument takes it: Its length, its
//! fingerprint and when it arrived, and never the content itself unless the
//! command was told to keep some of it.
//!
//! Content arrives through a pipe, in pieces, over time. Each piece is fed
//! into the digest as it is read and then let go, so nothing here holds a
//! clipboard's content beyond the bytes a caller asked to keep.

use std::time::Duration;

use crate::fingerprint::Sha256;
use crate::record::Native;

/// How much of a selection's content is read, how long a read may take, and
/// how much of it is kept in the capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContentLimits {
    /// A read stops here. What was read until then is fingerprinted.
    pub max_bytes: u64,
    /// The first bytes of the content that go into the capture. Zero, which
    /// is the default, keeps none.
    pub keep_bytes: usize,
    /// How long the source may take to deliver the whole content.
    pub read_timeout: Duration,
}

impl ContentLimits {
    pub(crate) const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;
    pub(crate) const DEFAULT_READ_TIMEOUT_SECS: u64 = 5;
}

/// How a read ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The source closed its end: The content is whole.
    EndOfData,
    /// The read stopped at the limit on its size.
    LimitReached,
    /// The source had not finished within the time a read may take.
    TimedOut,
    /// The command's window ended while the read was going on.
    WindowClosed,
    /// The pipe could not be read.
    Failed(String),
}

impl Ended {
    fn label(&self) -> &'static str {
        match self {
            Self::EndOfData => "end_of_data",
            Self::LimitReached => "limit_reached",
            Self::TimedOut => "timed_out",
            Self::WindowClosed => "window_ended",
            Self::Failed(_) => "failed",
        }
    }
}

/// A read that is going on.
#[derive(Debug)]
pub(crate) struct ContentRead {
    digest: Sha256,
    kept: Vec<u8>,
    limits: ContentLimits,
    first_byte_ns: Option<u64>,
}

/// What a finished read saw of the content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContentSeen {
    pub bytes: u64,
    /// The SHA-256 of the bytes that were read, which is the whole content
    /// only when the read ended with the end of the data.
    pub sha256: String,
    pub ended: Ended,
    pub first_byte_ns: Option<u64>,
    pub end_ns: u64,
    /// The first bytes of the content, when the command was told to keep some.
    pub kept: Option<Vec<u8>>,
}

impl ContentRead {
    pub(crate) fn begin(limits: ContentLimits) -> Self {
        Self {
            digest: Sha256::default(),
            kept: Vec::new(),
            limits,
            first_byte_ns: None,
        }
    }

    /// Take a piece that arrived at `arrival_ns`. The answer is whether the
    /// read goes on: False when the size limit is reached.
    pub(crate) fn feed(&mut self, piece: &[u8], arrival_ns: u64) -> bool {
        if piece.is_empty() {
            return true;
        }
        self.first_byte_ns.get_or_insert(arrival_ns);
        let room = self.limits.max_bytes.saturating_sub(self.digest.length());
        let taken = &piece[..piece.len().min(usize::try_from(room).unwrap_or(usize::MAX))];
        let keep = self.limits.keep_bytes.saturating_sub(self.kept.len());
        self.kept.extend_from_slice(&taken[..taken.len().min(keep)]);
        self.digest.update(taken);
        self.digest.length() < self.limits.max_bytes
    }

    pub(crate) fn finish(self, ended: Ended, end_ns: u64) -> ContentSeen {
        ContentSeen {
            bytes: self.digest.length(),
            sha256: self.digest.finish(),
            ended,
            first_byte_ns: self.first_byte_ns,
            end_ns,
            kept: (self.limits.keep_bytes > 0).then_some(self.kept),
        }
    }
}

/// The fields a record carries about content: Its length, its fingerprint,
/// how the read ended, and the kept bytes when some were asked for. Kept
/// bytes that are text are recorded as text, and others as bytes.
pub(crate) fn content_fields(seen: &ContentSeen) -> Vec<(String, Native)> {
    let mut fields = vec![
        ("bytes".to_owned(), Native::U64(seen.bytes)),
        ("sha256".to_owned(), Native::Str(seen.sha256.clone())),
        (
            "complete".to_owned(),
            Native::Bool(seen.ended == Ended::EndOfData),
        ),
        (
            "ended".to_owned(),
            Native::Str(seen.ended.label().to_owned()),
        ),
    ];
    if let Ended::Failed(why) = &seen.ended {
        fields.push(("error".to_owned(), Native::Str(why.clone())));
    }
    if let Some(kept) = &seen.kept {
        fields.push((
            "content_kept".to_owned(),
            match std::str::from_utf8(kept) {
                Ok(text) => Native::Str(text.to_owned()),
                Err(_) => Native::Bytes(kept.clone()),
            },
        ));
    }
    fields
}

/// The fields of content the instrument itself holds whole, as the content a
/// driver puts on the clipboard: Length and fingerprint, and the content
/// only when the command was told to keep it.
pub(crate) fn own_content_fields(content: &[u8], keep_bytes: usize) -> Vec<(String, Native)> {
    let mut fields = vec![
        ("bytes".to_owned(), Native::U64(content.len() as u64)),
        (
            "sha256".to_owned(),
            Native::Str(crate::fingerprint::sha256_hex(content)),
        ),
    ];
    if keep_bytes > 0 {
        let kept = &content[..content.len().min(keep_bytes)];
        fields.push((
            "content_kept".to_owned(),
            match std::str::from_utf8(kept) {
                Ok(text) => Native::Str(text.to_owned()),
                Err(_) => Native::Bytes(kept.to_vec()),
            },
        ));
    }
    fields
}

/// The text mime types a selection is read as when none was named, in the
/// order they are looked for.
pub(crate) const TEXT_MIME_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];

/// The mime type to read a selection as: The first of `wanted` that is
/// offered, or of the text types when none was named. Nothing when none of
/// them is offered, which is an answer and is recorded as one.
pub(crate) fn mime_to_read<'a>(offered: &'a [String], wanted: &[String]) -> Option<&'a str> {
    let first_offered = |candidate: &str| offered.iter().find(|mime| mime.as_str() == candidate);
    if wanted.is_empty() {
        TEXT_MIME_TYPES.iter().find_map(|mime| first_offered(mime))
    } else {
        wanted.iter().find_map(|mime| first_offered(mime))
    }
    .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::sha256_hex;

    const LIMITS: ContentLimits = ContentLimits {
        max_bytes: 1024,
        keep_bytes: 0,
        read_timeout: Duration::from_secs(1),
    };

    #[test]
    fn content_is_fingerprinted_and_never_kept_by_default() {
        let mut read = ContentRead::begin(LIMITS);
        assert!(read.feed(b"hunter2 ", 100));
        assert!(read.feed(b"", 150));
        assert!(read.feed(b"is a password", 200));
        let seen = read.finish(Ended::EndOfData, 300);
        assert_eq!(seen.bytes, 21);
        assert_eq!(seen.sha256, sha256_hex(b"hunter2 is a password"));
        assert_eq!((seen.first_byte_ns, seen.end_ns), (Some(100), 300));
        assert_eq!(seen.kept, None);

        let fields = Native::Map(content_fields(&seen));
        assert_eq!(fields.get("bytes").and_then(Native::as_u64), Some(21));
        assert!(matches!(fields.get("complete"), Some(Native::Bool(true))));
        assert_eq!(
            fields.get("ended").and_then(Native::as_str),
            Some("end_of_data")
        );
        assert!(fields.get("content_kept").is_none());
        assert!(!fields.to_text().contains("hunter2"));
    }

    #[test]
    fn only_the_bytes_asked_for_are_kept_and_text_is_kept_as_text() {
        let limits = ContentLimits {
            keep_bytes: 5,
            ..LIMITS
        };
        let mut read = ContentRead::begin(limits);
        read.feed(b"hel", 1);
        read.feed(b"lo, world", 2);
        let seen = read.finish(Ended::EndOfData, 3);
        assert_eq!(seen.kept.as_deref(), Some(&b"hello"[..]));
        let fields = Native::Map(content_fields(&seen));
        assert_eq!(
            fields.get("content_kept").and_then(Native::as_str),
            Some("hello")
        );
        // The fingerprint is of the whole content, whatever was kept.
        assert_eq!(seen.sha256, sha256_hex(b"hello, world"));

        let mut binary = ContentRead::begin(limits);
        binary.feed(&[0xff, 0xfe, 0x00], 1);
        let seen = binary.finish(Ended::EndOfData, 2);
        let fields = Native::Map(content_fields(&seen));
        assert!(matches!(
            fields.get("content_kept"),
            Some(Native::Bytes(kept)) if kept == &[0xff, 0xfe, 0x00]
        ));
    }

    #[test]
    fn a_read_stops_at_its_size_limit_and_says_it_is_not_whole() {
        let limits = ContentLimits {
            max_bytes: 4,
            ..LIMITS
        };
        let mut read = ContentRead::begin(limits);
        assert!(read.feed(b"ab", 1));
        assert!(!read.feed(b"cdef", 2));
        let seen = read.finish(Ended::LimitReached, 3);
        assert_eq!(seen.bytes, 4);
        assert_eq!(seen.sha256, sha256_hex(b"abcd"));
        let fields = Native::Map(content_fields(&seen));
        assert!(matches!(fields.get("complete"), Some(Native::Bool(false))));
        assert_eq!(
            fields.get("ended").and_then(Native::as_str),
            Some("limit_reached")
        );

        let failed = ContentRead::begin(LIMITS).finish(Ended::Failed("EIO".to_owned()), 9);
        let fields = Native::Map(content_fields(&failed));
        assert_eq!(fields.get("error").and_then(Native::as_str), Some("EIO"));
        assert_eq!(failed.first_byte_ns, None);
    }

    #[test]
    fn the_instruments_own_content_is_recorded_by_fingerprint_too() {
        let fields = Native::Map(own_content_fields(b"marker", 0));
        assert_eq!(fields.get("bytes").and_then(Native::as_u64), Some(6));
        assert_eq!(
            fields.get("sha256").and_then(Native::as_str),
            Some(sha256_hex(b"marker").as_str())
        );
        assert!(fields.get("content_kept").is_none());
        let kept = Native::Map(own_content_fields(b"marker", 3));
        assert_eq!(
            kept.get("content_kept").and_then(Native::as_str),
            Some("mar")
        );
    }

    #[test]
    fn a_selection_is_read_as_the_first_wanted_type_that_is_offered() {
        let offered: Vec<String> = ["image/png", "text/plain", "text/plain;charset=utf-8"]
            .map(str::to_owned)
            .into();
        assert_eq!(
            mime_to_read(&offered, &[]),
            Some("text/plain;charset=utf-8")
        );
        assert_eq!(
            mime_to_read(&offered, &["text/html".to_owned(), "image/png".to_owned()]),
            Some("image/png")
        );
        assert_eq!(mime_to_read(&offered, &["text/html".to_owned()]), None);
        let image_only = vec!["image/png".to_owned()];
        assert_eq!(mime_to_read(&image_only, &[]), None);
    }
}
