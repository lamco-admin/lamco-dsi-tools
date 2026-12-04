//! The faithful native record: the Observer's canonical Layer-0 artifact.
//!
//! A record is recorded verbatim: no health mapping, no clock unification, no
//! field normalization. It pairs a self-describing native payload (the
//! dissection tree) with an open provenance/framing wrapper. Interpretation
//! (health, correlation, comparison) is a separate layer that *reads* records;
//! it never mutates them.
//!
//! The wrapper carries only the dimensions a given protocol actually exercises;
//! the variant set is deliberately open, so unknown
//! protocols extend it rather than being forced into it.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::timing::{self, ClockSource, Stamp};

/// A self-describing native value: the dissection tree.
///
/// Preserves exact wire types and, via `Map`, native field order and names
/// (including quirks). A resource that is not a plain value (an fd / live
/// handle) is recorded as an [`Native::OpaqueRes`] marker, never as fabricated
/// bytes: "this cannot be captured as a value" is itself the faithful record.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Native {
    /// The protocol's own "no value" (a JSON null), which is not the same as
    /// a field the instrument failed to read.
    Null,
    Bool(bool),
    U32(u32),
    U64(u64),
    I32(i32),
    I64(i64),
    F64(f64),
    Str(String),
    Bytes(Vec<u8>),
    List(Vec<Native>),
    /// Ordered key/value pairs, which preserve native field names and wire order.
    Map(Vec<(String, Native)>),
    /// A non-value resource (fd / handle): a faithful marker plus metadata.
    OpaqueRes {
        kind: ResKind,
        meta: Vec<(String, Native)>,
    },
}

/// The key under which a fact that could not be read carries its reason.
const NOT_READ: &str = "not_read";

impl Native {
    /// A fact that was looked for and could not be read, with the reason.
    ///
    /// A dissector records this in the place of the value. It never puts a
    /// default or a guess there: an empty string or a zero would read as an
    /// observation.
    pub(crate) fn not_read(reason: impl Into<String>) -> Self {
        Self::Map(vec![(NOT_READ.to_owned(), Self::Str(reason.into()))])
    }

    /// The reason, when this is a fact that could not be read.
    pub(crate) fn why_not_read(&self) -> Option<&str> {
        match self {
            Self::Map(fields) if fields.len() == 1 && fields[0].0 == NOT_READ => {
                fields[0].1.as_str()
            }
            _ => None,
        }
    }

    /// A number a protocol defines as one of an enumeration: The number as
    /// sent, under `raw`, and under `name` the name the protocol's own
    /// definition gives it. A number the table does not hold gets no name:
    /// It is never guessed, and the raw number is there either way.
    pub(crate) fn enumerated(raw: u32, table: &[(u32, &str)]) -> Self {
        let mut fields = vec![("raw".to_owned(), Self::U32(raw))];
        if let Some((_, name)) = table.iter().find(|(value, _)| *value == raw) {
            fields.push(("name".to_owned(), Self::Str((*name).to_owned())));
        }
        Self::Map(fields)
    }

    /// A number a protocol defines as a set of bits: The number as sent,
    /// under `raw`, and under `names` the protocol's names for the bits that
    /// are set. A set bit the table does not hold is under `unnamed_bits`,
    /// which is absent when every set bit has a name.
    pub(crate) fn bitmask(raw: u32, table: &[(u32, &str)]) -> Self {
        let names = table
            .iter()
            .filter(|(bit, _)| raw & bit != 0)
            .map(|(_, name)| Self::Str((*name).to_owned()))
            .collect();
        let known = table.iter().fold(0, |all, (bit, _)| all | bit);
        let mut fields = vec![
            ("raw".to_owned(), Self::U32(raw)),
            ("names".to_owned(), Self::List(names)),
        ];
        if raw & !known != 0 {
            fields.push(("unnamed_bits".to_owned(), Self::U32(raw & !known)));
        }
        Self::Map(fields)
    }

    /// A JSON value as a record value, keeping key order and number kind.
    pub(crate) fn from_json(value: &serde_json::Value) -> Self {
        use serde_json::Value;
        match value {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Number(n) => n
                .as_u64()
                .map(Self::U64)
                .or_else(|| n.as_i64().map(Self::I64))
                .or_else(|| n.as_f64().map(Self::F64))
                .unwrap_or_else(|| Self::Str(n.to_string())),
            Value::String(s) => Self::Str(s.clone()),
            Value::Array(items) => Self::List(items.iter().map(Self::from_json).collect()),
            Value::Object(fields) => Self::Map(
                fields
                    .iter()
                    .map(|(key, value)| (key.clone(), Self::from_json(value)))
                    .collect(),
            ),
        }
    }

    /// A field of a map, by its native name.
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// A field several maps down.
    pub(crate) fn at(&self, path: &[&str]) -> Option<&Self> {
        path.iter().try_fold(self, |value, key| value.get(key))
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Any non-negative integer, whatever width it was recorded at.
    pub(crate) fn as_u64(&self) -> Option<u64> {
        match self {
            Self::U32(v) => Some(u64::from(*v)),
            Self::U64(v) => Some(*v),
            Self::I32(v) => u64::try_from(*v).ok(),
            Self::I64(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }

    pub(crate) fn as_list(&self) -> Option<&[Self]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    /// The value on one line, for a text report. A fact that was not read
    /// says so and says why.
    pub(crate) fn to_text(&self) -> String {
        if let Some(reason) = self.why_not_read() {
            return format!("not read ({reason})");
        }
        match self {
            Self::Null => "null".to_owned(),
            Self::Bool(v) => v.to_string(),
            Self::U32(v) => v.to_string(),
            Self::U64(v) => v.to_string(),
            Self::I32(v) => v.to_string(),
            Self::I64(v) => v.to_string(),
            Self::F64(v) => v.to_string(),
            Self::Str(v) => v.clone(),
            Self::Bytes(v) => format!("{} bytes", v.len()),
            Self::List(items) => {
                let parts: Vec<String> = items.iter().map(Self::to_text).collect();
                format!("[{}]", parts.join(", "))
            }
            Self::Map(fields) => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|(key, value)| format!("{key}: {}", value.to_text()))
                    .collect();
                format!("{{{}}}", parts.join(", "))
            }
            Self::OpaqueRes { kind, .. } => format!("<{kind:?}>"),
        }
    }
}

/// Why a payload is a marker rather than a value (serializability, dim 4b).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResKind {
    /// A live kernel handle (for example an `SCM_RIGHTS` fd), which cannot be serialized.
    LiveHandle,
    /// Readable exactly once, consumed on read (e.g. a pipe fd).
    Consumable,
    /// Snapshot-able now (e.g. an mmap-able keymap fd), recorded here as a marker.
    Snapshotable,
}

/// Whether an op was demanded by a peer (pull) or pushed by the protocol.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Initiative {
    PeerPull,
    ProtocolPush,
}

/// How the fact was known (dim 2). Never assume "event".
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Event,
    Sample { interval_ms: u64 },
    Derived,
    ContinuousStream,
    Snapshot,
    Op { initiative: Initiative },
}

/// A correlation key linking this record to another (dim 6).
///
/// The *edge* is built by the interpretation layer; the record only carries the
/// key exactly as it appeared on the wire.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Correlation {
    /// A sender-assigned id (serial, stream id, …).
    Id(u64),
    /// Order-sensitive positional correlation (FIFO).
    Positional(u64),
}

/// Lifecycle phase of an addressable resource (dim 7).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Created,
    Updated,
    Removed,
}

/// A long-lived addressable resource the record concerns (dim 7).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Resource {
    /// Native kind ("session", "frame", …).
    pub kind: String,
    pub id: u64,
    pub phase: Phase,
}

/// A faithful native record: one observation, verbatim, with provenance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    /// Stable mechanism identity, decoupled from transport endpoint. Borrowed
    /// when a dissector wrote the record, owned when it was read from a file.
    pub mechanism_id: Cow<'static, str>,
    /// Dotted id prefix for reports (e.g. `capture.ext_image_copy`).
    pub finding_prefix: Cow<'static, str>,
    /// The native member / event / op name, verbatim.
    pub member: String,
    /// How the fact was known (dim 2).
    pub kind: Kind,
    /// Native timestamps with per-stamp clock provenance (dim 1); 0..n, distinct.
    pub stamps: Vec<Stamp>,
    /// When the instrument observed it: a reading of the instrument's
    /// `CLOCK_MONOTONIC`, present on every record whatever native stamps it has.
    /// The capture header names the machine and boot that clock belongs to.
    pub instrument_arrival_ns: u64,
    /// Enclosing batch/delimiter this member belongs to (dim 3).
    pub batch_ref: Option<u64>,
    /// Correlation key (dim 6), if any.
    pub correlation: Option<Correlation>,
    /// Addressable resource (dim 7), if any.
    pub resource: Option<Resource>,
    /// The self-describing native payload (the dissection tree).
    pub payload: Native,
}

impl Record {
    /// A record whose only time is when the instrument read it: the protocol
    /// gave no timestamp of its own.
    pub(crate) fn observed_at(
        (mechanism_id, finding_prefix): (&'static str, &'static str),
        member: &str,
        kind: Kind,
        payload: Native,
        arrival_ns: u64,
    ) -> Self {
        Self {
            mechanism_id: Cow::Borrowed(mechanism_id),
            finding_prefix: Cow::Borrowed(finding_prefix),
            member: member.to_owned(),
            kind,
            stamps: vec![Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: arrival_ns,
                role: "observed".to_owned(),
            }],
            instrument_arrival_ns: arrival_ns,
            batch_ref: None,
            correlation: None,
            resource: None,
            payload,
        }
    }

    /// [`Self::observed_at`], read now.
    pub(crate) fn observed_now(
        mechanism: (&'static str, &'static str),
        member: &str,
        kind: Kind,
        payload: Native,
    ) -> Self {
        Self::observed_at(mechanism, member, kind, payload, timing::monotonic_now_ns())
    }

    /// A field of the payload, by its native name.
    pub(crate) fn field(&self, key: &str) -> Option<&Native> {
        self.payload.get(key)
    }

    /// The first stamp with this role.
    pub(crate) fn stamp(&self, role: &str) -> Option<&Stamp> {
        self.stamps.iter().find(|s| s.role == role)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_enumerated_number_is_named_only_when_its_protocol_names_it() {
        let table = [(1, "monitor"), (2, "window")];
        let known = Native::enumerated(2, &table);
        assert!(matches!(known.get("raw"), Some(Native::U32(2))));
        assert_eq!(known.get("name").and_then(Native::as_str), Some("window"));

        let unknown = Native::enumerated(9, &table);
        assert!(matches!(unknown.get("raw"), Some(Native::U32(9))));
        assert!(unknown.get("name").is_none());
    }

    #[test]
    fn a_bitmask_names_its_set_bits_and_keeps_the_ones_it_cannot_name() {
        let table = [(1, "hidden"), (2, "embedded"), (4, "metadata")];
        let two = Native::bitmask(6, &table);
        assert!(matches!(two.get("raw"), Some(Native::U32(6))));
        assert_eq!(two.get("names").unwrap().to_text(), "[embedded, metadata]");
        assert!(two.get("unnamed_bits").is_none());

        let none = Native::bitmask(0, &table);
        assert_eq!(none.get("names").unwrap().to_text(), "[]");

        let extra = Native::bitmask(0b1_0001, &table);
        assert_eq!(extra.get("names").unwrap().to_text(), "[hidden]");
        assert!(matches!(extra.get("unnamed_bits"), Some(Native::U32(16))));
    }

    #[test]
    fn a_fact_that_was_not_read_carries_its_reason_and_never_a_value() {
        let fact = Native::not_read("the variable is not set");
        assert_eq!(fact.why_not_read(), Some("the variable is not set"));
        assert_eq!(fact.to_text(), "not read (the variable is not set)");
        assert_eq!(fact.as_str(), None);

        let json = serde_json::to_value(&fact).unwrap();
        assert_eq!(json["map"][0][0], "not_read");

        // An ordinary one-field map is not mistaken for it.
        let ordinary = Native::Map(vec![("version".to_owned(), Native::U32(2))]);
        assert_eq!(ordinary.why_not_read(), None);
    }

    #[test]
    fn json_keeps_its_structure_number_kinds_and_nulls() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"id": 52, "offset": -250, "load": 0.5, "error": null, "ports": [1, 2],
                "info": {"props": {"node.name": "example"}}}"#,
        )
        .unwrap();
        let native = Native::from_json(&value);

        assert!(matches!(native.get("id"), Some(Native::U64(52))));
        assert!(matches!(native.get("offset"), Some(Native::I64(-250))));
        assert!(matches!(native.get("load"), Some(Native::F64(_))));
        assert!(matches!(native.get("error"), Some(Native::Null)));
        assert_eq!(
            native
                .get("ports")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(2)
        );
        assert_eq!(
            native
                .at(&["info", "props", "node.name"])
                .and_then(Native::as_str),
            Some("example")
        );
        assert!(native.at(&["info", "missing"]).is_none());
        assert_eq!(native.get("id").and_then(Native::as_u64), Some(52));
        assert_eq!(native.get("offset").and_then(Native::as_u64), None);
    }
}
