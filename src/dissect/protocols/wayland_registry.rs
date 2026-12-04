//! The Wayland registry: every global the compositor advertises.
//!
//! One record per `wl_registry.global` event, with the interface name and the
//! version exactly as advertised. Nothing is classified here. Which globals
//! matter for what, and which are missing, is an interpretation and lives in
//! `crate::lens::protocol_classes`.

use anyhow::Result;
use serde::Serialize;

use crate::capture::{CaptureSink, Gates};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::protocol_classes::{self, Classification};
use crate::record::{Kind, Native, Phase, Record, Resource};
use crate::timing;
use crate::transport::wayland::{self, Global};
use crate::transport::{Fault, host};

const MECHANISM: (&str, &str) = ("wayland-registry", "protocols.wayland_registry");

/// The member every record here has: the event the registry sent.
const GLOBAL_MEMBER: &str = "wl_registry.global";

/// One advertised global as a record.
pub(crate) fn global_record(global: &Global, arrival_ns: u64) -> Record {
    let mut record = Record::observed_at(
        MECHANISM,
        GLOBAL_MEMBER,
        Kind::Event,
        Native::Map(vec![
            ("name".to_owned(), Native::U32(global.name)),
            (
                "interface".to_owned(),
                Native::Str(global.interface.clone()),
            ),
            ("version".to_owned(), Native::U32(global.version)),
        ]),
        arrival_ns,
    );
    record.resource = Some(Resource {
        kind: "global".to_owned(),
        id: u64::from(global.name),
        phase: Phase::Created,
    });
    record
}

struct RegistryDissector {
    descriptor: Descriptor,
}

#[async_trait::async_trait(?Send)]
impl Dissector for RegistryDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    /// The registry round trip blocks on the display socket, so it runs on a
    /// blocking task. The globals arrive in one burst and are stamped with the
    /// time the burst had been read.
    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let globals = tokio::task::spawn_blocking(wayland::enumerate_globals)
            .await
            .map_err(|e| Fault::failed(format!("the registry task did not finish: {e}")))??;
        let arrival_ns = timing::monotonic_now_ns();
        Ok(globals
            .iter()
            .map(|global| global_record(global, arrival_ns))
            .collect())
    }
}

pub(crate) fn dissector() -> Box<dyn Dissector> {
    Box::new(RegistryDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "protocols",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
    })
}

/// What `wayland protocols` adds to the records.
#[derive(Debug, Serialize)]
struct ProtocolsSummary {
    wayland_display: Option<String>,
    total_globals: usize,
    /// An interpretation of the records by a built-in table.
    classification: Classification,
}

/// `wayland protocols`: read the registry, print it, then classify it.
pub(crate) async fn run(tool: &'static str, sink: &CaptureSink) -> Result<()> {
    let capture = dissector::capture_from(tool, dissector().as_mut()).await?;
    let summary = ProtocolsSummary {
        wayland_display: host::env_var("WAYLAND_DISPLAY"),
        total_globals: capture.records.len(),
        classification: protocol_classes::classify(&capture.records),
    };

    if sink.emit(&capture.with_summary(&summary))? {
        return Ok(());
    }

    print_protocols(
        summary.wayland_display.as_deref(),
        &capture.records,
        &summary.classification,
    );
    Ok(())
}

/// What `wayland protocols` prints: The globals as advertised, then their
/// classification.
pub(crate) fn print_protocols(
    display: Option<&str>,
    records: &[Record],
    classification: &Classification,
) {
    println!("=== Wayland globals ===");
    println!("Display: {}", display.unwrap_or("not set"));
    println!("Globals advertised: {}", records.len());
    for record in records {
        println!(
            "  {} v{}",
            record
                .field("interface")
                .map_or_else(String::new, Native::to_text),
            record
                .field("version")
                .map_or_else(String::new, Native::to_text),
        );
    }
    println!();
    protocol_classes::print(classification);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_global_is_recorded_exactly_as_advertised() {
        let global = Global {
            name: 41,
            interface: "ext_image_copy_capture_manager_v1".to_owned(),
            version: 1,
        };
        let record = global_record(&global, 7_000);

        assert_eq!(record.member, "wl_registry.global");
        // The lens that reads these records knows the member by the same name.
        assert_eq!(GLOBAL_MEMBER, protocol_classes::GLOBAL_MEMBER);
        assert_eq!(record.instrument_arrival_ns, 7_000);
        assert_eq!(record.stamps.len(), 1);
        assert_eq!(
            record.field("interface").and_then(Native::as_str),
            Some("ext_image_copy_capture_manager_v1")
        );
        assert!(matches!(record.field("version"), Some(Native::U32(1))));
        assert!(matches!(record.field("name"), Some(Native::U32(41))));
        // No classification of any kind is in the record.
        let Native::Map(fields) = &record.payload else {
            panic!("expected a map payload");
        };
        assert_eq!(fields.len(), 3);
        assert_eq!(record.resource.as_ref().map(|r| r.id), Some(41));
    }
}
