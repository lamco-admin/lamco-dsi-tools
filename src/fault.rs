//! What a transport, a dissector or a command reports when it could not do
//! what was asked.
//!
//! The kind says which of four things happened, and callers decide on the kind
//! and never on the wording of a message. This sits outside `crate::transport`
//! so that code which only reads stored captures can name a fault without
//! depending on anything that touches the system.

use std::fmt;

use serde::Serialize;

/// Which of the four ways a transport can fall short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FaultKind {
    /// The thing asked for does not exist on this machine: no such bus, no
    /// such program, no such interface. A faithful negative.
    NotAvailable,
    /// It exists and said no: a permission dialog was declined, or access was
    /// denied.
    Refused,
    /// It exists, was reached, and went wrong.
    Failed,
    /// No answer arrived within the limit the caller set.
    TimedOut,
}

impl FaultKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NotAvailable => "not available",
            Self::Refused => "refused",
            Self::Failed => "failed",
            Self::TimedOut => "timed out",
        }
    }
}

/// The error a D-Bus peer answered a call with: Its name, and the message it
/// sent beside the name. Both are the peer's own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BusError {
    /// For example `org.freedesktop.DBus.Error.Failed`.
    pub name: String,
    /// Absent when the error reply carried no text.
    pub message: Option<String>,
}

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.message {
            Some(message) => write!(f, "{}: {message}", self.name),
            None => write!(f, "{} (with no message)", self.name),
        }
    }
}

/// What a transport reports when it could not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Fault {
    pub kind: FaultKind,
    pub message: String,
    /// The D-Bus error behind the fault, when a bus peer raised one. The
    /// message holds it too, so a reader of the text alone loses nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bus_error: Option<BusError>,
}

impl Fault {
    pub(crate) fn not_available(message: impl Into<String>) -> Self {
        Self {
            kind: FaultKind::NotAvailable,
            message: message.into(),
            bus_error: None,
        }
    }

    pub(crate) fn refused(message: impl Into<String>) -> Self {
        Self {
            kind: FaultKind::Refused,
            message: message.into(),
            bus_error: None,
        }
    }

    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Self {
            kind: FaultKind::Failed,
            message: message.into(),
            bus_error: None,
        }
    }

    pub(crate) fn timed_out(message: impl Into<String>) -> Self {
        Self {
            kind: FaultKind::TimedOut,
            message: message.into(),
            bus_error: None,
        }
    }

    /// The same fault, naming the D-Bus error it came from.
    pub(crate) fn raised_as(mut self, bus_error: BusError) -> Self {
        self.bus_error = Some(bus_error);
        self
    }

    /// The fault inside a command's error, when a transport raised one.
    /// Anything else a command fails with is a plain failure.
    pub(crate) fn of_error(error: &anyhow::Error) -> Self {
        error
            .downcast_ref::<Self>()
            .cloned()
            .unwrap_or_else(|| Self::failed(format!("{error:#}")))
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.label(), self.message)
    }
}

impl std::error::Error for Fault {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_survives_being_carried_as_a_command_error() {
        let carried = anyhow::Error::new(Fault::refused("the dialog was declined"))
            .context("opening the session");
        let found = Fault::of_error(&carried);
        assert_eq!(found.kind, FaultKind::Refused);
        assert_eq!(found.message, "the dialog was declined");
    }

    #[test]
    fn an_error_no_transport_raised_is_a_plain_failure() {
        let other = anyhow::anyhow!("writing the report: disk full");
        let found = Fault::of_error(&other);
        assert_eq!(found.kind, FaultKind::Failed);
        assert!(found.message.contains("disk full"));
    }

    #[test]
    fn a_bus_error_is_serialized_only_when_there_is_one() {
        let plain = serde_json::to_value(Fault::failed("it went wrong")).unwrap();
        assert!(plain.get("bus_error").is_none());

        let named = Fault::failed("calling X: org.example.Error.Failed: no").raised_as(BusError {
            name: "org.example.Error.Failed".to_owned(),
            message: Some("no".to_owned()),
        });
        let json = serde_json::to_value(&named).unwrap();
        assert_eq!(json["bus_error"]["name"], "org.example.Error.Failed");
        assert_eq!(json["bus_error"]["message"], "no");
        // It survives being carried as a command's error.
        let carried = anyhow::Error::new(named.clone()).context("opening");
        assert_eq!(Fault::of_error(&carried), named);
    }

    #[test]
    fn a_bus_error_reads_as_its_name_and_its_message() {
        let with = BusError {
            name: "org.freedesktop.DBus.Error.Failed".to_owned(),
            message: Some("No streams available".to_owned()),
        };
        assert_eq!(
            with.to_string(),
            "org.freedesktop.DBus.Error.Failed: No streams available"
        );
        let without = BusError {
            name: "org.example.Error.Odd".to_owned(),
            message: None,
        };
        assert_eq!(
            without.to_string(),
            "org.example.Error.Odd (with no message)"
        );
    }

    #[test]
    fn the_kind_serializes_in_snake_case() {
        let json = serde_json::to_value(Fault::timed_out("no answer")).unwrap();
        assert_eq!(json["kind"], "timed_out");
        assert_eq!(json["message"], "no answer");
        assert_eq!(
            serde_json::to_value(FaultKind::NotAvailable).unwrap(),
            "not_available"
        );
    }
}
