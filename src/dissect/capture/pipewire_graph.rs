//! The `PipeWire` object graph, one record per object.
//!
//! Each object `pw-dump` prints becomes a record holding that object verbatim:
//! its id, type, permissions, info, properties and parameters, with the dump's
//! own field names. The daemon's version is recorded separately, read from the
//! core object, which is where the daemon reports it.
//!
//! A dump that was not valid JSON as printed, and was read with its keyless
//! values left out, has one more record saying so: the parser's error, and
//! each value that was skipped with the line and object it was in.
//!
//! The dump is a snapshot and carries no time, so the only stamp is when the
//! instrument read it. The core object holds the user and host name, and
//! client objects hold process ids: a capture is to be reviewed before it is
//! shared.

use anyhow::Result;
use serde::Serialize;
use serde_json::Value;

use crate::capture::{CaptureSink, Gates};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::record::{Kind, Native, Phase, Record, Resource};
use crate::timing;
use crate::transport::pipewire::{self, Dump, DumpRepair};

const MECHANISM: (&str, &str) = ("pipewire-graph", "capture.pipewire_graph");

const CORE_TYPE: &str = "PipeWire:Interface:Core";
const NODE_TYPE: &str = "PipeWire:Interface:Node";

/// The member of the record that holds the daemon's version.
const CORE_VERSION_MEMBER: &str = "core_version";

/// The member of the record that says the dump was malformed and what was
/// skipped to read it.
const MALFORMED_MEMBER: &str = "dump_malformed";

/// One object of the dump, verbatim. The member is the object's own type.
fn object_record(object: &Value, arrival_ns: u64) -> Record {
    let member = object
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("object");
    let mut record = Record::observed_at(
        MECHANISM,
        member,
        Kind::Snapshot,
        Native::from_json(object),
        arrival_ns,
    );
    record.resource = object.get("id").and_then(Value::as_u64).map(|id| Resource {
        kind: "object".to_owned(),
        id,
        phase: Phase::Updated,
    });
    record
}

/// The daemon's version as the core object reports it, or why it was not read.
fn core_version_record(objects: &[Value], arrival_ns: u64) -> Record {
    let core = objects
        .iter()
        .find(|o| o.get("type").and_then(Value::as_str) == Some(CORE_TYPE));
    let version = match core {
        None => Native::not_read("the dump holds no core object"),
        Some(core) => core
            .pointer("/info/version")
            .and_then(Value::as_str)
            .map_or_else(
                || Native::not_read("the core object has no info.version"),
                |v| Native::Str(v.to_owned()),
            ),
    };
    Record::observed_at(
        MECHANISM,
        CORE_VERSION_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("version".to_owned(), version),
            (
                "source".to_owned(),
                Native::Str("info.version of the core object in pw-dump".to_owned()),
            ),
        ]),
        arrival_ns,
    )
}

/// What was wrong with the dump as printed, and what was left out to read
/// the rest. Each skipped value names the object it was inside, by the `id`
/// that object has in the dump.
fn malformed_record(repair: &DumpRepair, objects: &[Value], arrival_ns: u64) -> Record {
    let skipped = repair
        .skipped
        .iter()
        .map(|value| {
            let object = objects.get(value.object_index);
            let mut fields = vec![
                ("line".to_owned(), Native::U64(value.line as u64)),
                (
                    "object_index".to_owned(),
                    Native::U64(value.object_index as u64),
                ),
                (
                    "object_id".to_owned(),
                    object
                        .and_then(|o| o.get("id"))
                        .and_then(Value::as_u64)
                        .map_or_else(
                            || Native::not_read("the object it was in has no numeric id"),
                            Native::U64,
                        ),
                ),
            ];
            if let Some(kind) = object.and_then(|o| o.get("type")).and_then(Value::as_str) {
                fields.push(("object_type".to_owned(), Native::Str(kind.to_owned())));
            }
            fields.push(("text".to_owned(), Native::Str(value.text.clone())));
            Native::Map(fields)
        })
        .collect();
    Record::observed_at(
        MECHANISM,
        MALFORMED_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            (
                "parse_error".to_owned(),
                Native::Str(repair.parse_error.clone()),
            ),
            (
                "repair".to_owned(),
                Native::Str(
                    "each value that stood in an object with no key was left out; nothing was \
                     put in its place"
                        .to_owned(),
                ),
            ),
            ("skipped".to_owned(), Native::List(skipped)),
            ("objects_read".to_owned(), Native::U64(objects.len() as u64)),
        ]),
        arrival_ns,
    )
}

/// Every record for one dump.
fn records_of(dump: &Dump, arrival_ns: u64) -> Vec<Record> {
    let objects = &dump.objects;
    std::iter::once(core_version_record(objects, arrival_ns))
        .chain(
            dump.repair
                .iter()
                .map(|repair| malformed_record(repair, objects, arrival_ns)),
        )
        .chain(objects.iter().map(|o| object_record(o, arrival_ns)))
        .collect()
}

struct GraphDissector {
    descriptor: Descriptor,
}

#[async_trait::async_trait(?Send)]
impl Dissector for GraphDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let dump = pipewire::dump().await?;
        Ok(records_of(&dump, timing::monotonic_now_ns()))
    }
}

pub(crate) fn dissector() -> Box<dyn Dissector> {
    Box::new(GraphDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "capture",
            transport: "program",
            observability: "polled",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
    })
}

/// A node as `pipewire diagnose` lists it, read from the node's record.
#[derive(Debug, Serialize, PartialEq, Eq)]
struct NodeLine {
    id: Option<u64>,
    name: Option<String>,
    media_class: Option<String>,
    application_name: Option<String>,
    state: Option<String>,
    input_ports: Option<u64>,
    output_ports: Option<u64>,
}

#[derive(Debug, Serialize)]
struct GraphSummary {
    core_version: Option<String>,
    total_objects: usize,
    /// How many keyless values were left out to read a malformed dump.
    /// Absent when the dump was valid as printed.
    values_skipped_as_malformed: Option<usize>,
    nodes: Vec<NodeLine>,
}

/// What `pipewire diagnose` says about a dump that had to be repaired.
fn print_malformed(record: &Record) {
    let text = |value: &Native, key: &str| value.get(key).map_or_else(String::new, Native::to_text);
    println!(
        "pw-dump's output was not valid JSON as printed: {}",
        record
            .field("parse_error")
            .map_or_else(String::new, Native::to_text)
    );
    println!("It was read with these values, which stood in an object with no key, left out:");
    for value in record
        .field("skipped")
        .and_then(Native::as_list)
        .unwrap_or_default()
    {
        println!(
            "  line {}, in object {} ({}): {}",
            text(value, "line"),
            text(value, "object_id"),
            text(value, "object_type"),
            text(value, "text")
        );
    }
    println!("Everything else in the dump is recorded as printed.\n");
}

fn summarize(records: &[Record]) -> GraphSummary {
    let text = |record: &Record, path: &[&str]| {
        record
            .payload
            .at(path)
            .and_then(Native::as_str)
            .map(str::to_owned)
    };
    let nodes = records
        .iter()
        .filter(|r| r.member == NODE_TYPE)
        .map(|r| NodeLine {
            id: r.field("id").and_then(Native::as_u64),
            name: text(r, &["info", "props", "node.name"]),
            media_class: text(r, &["info", "props", "media.class"]),
            application_name: text(r, &["info", "props", "application.name"]),
            state: text(r, &["info", "state"]),
            input_ports: r
                .payload
                .at(&["info", "n-input-ports"])
                .and_then(Native::as_u64),
            output_ports: r
                .payload
                .at(&["info", "n-output-ports"])
                .and_then(Native::as_u64),
        })
        .collect();

    GraphSummary {
        core_version: records
            .iter()
            .find(|r| r.member == CORE_VERSION_MEMBER)
            .and_then(|r| r.field("version"))
            .and_then(Native::as_str)
            .map(str::to_owned),
        total_objects: records
            .iter()
            .filter(|r| r.member != CORE_VERSION_MEMBER && r.member != MALFORMED_MEMBER)
            .count(),
        values_skipped_as_malformed: records
            .iter()
            .find(|r| r.member == MALFORMED_MEMBER)
            .and_then(|r| r.field("skipped"))
            .and_then(Native::as_list)
            .map(<[Native]>::len),
        nodes,
    }
}

fn print_node(node: &NodeLine) {
    let or_unset = |value: &Option<String>| value.clone().unwrap_or_else(|| "(not set)".to_owned());
    let count = |value: Option<u64>| value.map_or_else(|| "?".to_owned(), |n| n.to_string());
    println!(
        "  [{}] {}  class: {}  state: {}  ports: {} in, {} out",
        node.id.map_or_else(|| "?".to_owned(), |id| id.to_string()),
        or_unset(&node.name),
        or_unset(&node.media_class),
        or_unset(&node.state),
        count(node.input_ports),
        count(node.output_ports),
    );
    if let Some(application) = &node.application_name {
        println!("        application: {application}");
    }
}

/// `pipewire diagnose`: dump the graph and list its nodes.
pub(crate) async fn run(tool: &'static str, sink: &CaptureSink) -> Result<()> {
    let capture = dissector::capture_from(tool, dissector().as_mut()).await?;
    let summary = summarize(&capture.records);
    if !sink.emit(&capture.with_summary(&summary))? {
        print_graph(&capture.records, &summary);
    }
    Ok(())
}

fn print_graph(records: &[Record], summary: &GraphSummary) {
    println!("=== PipeWire graph ===");
    match records
        .iter()
        .find(|r| r.member == CORE_VERSION_MEMBER)
        .and_then(|r| r.field("version"))
    {
        Some(version) => println!("Daemon version: {}", version.to_text()),
        None => println!("Daemon version: not recorded"),
    }
    println!("Objects: {}", summary.total_objects);
    if let Some(malformed) = records.iter().find(|r| r.member == MALFORMED_MEMBER) {
        println!();
        print_malformed(malformed);
    }

    let is_video = |node: &&NodeLine| {
        node.media_class
            .as_deref()
            .is_some_and(|class| class.contains("Video"))
    };
    let video: Vec<&NodeLine> = summary.nodes.iter().filter(is_video).collect();
    println!(
        "\nNodes whose media.class contains \"Video\" ({}):",
        video.len()
    );
    for node in video {
        print_node(node);
    }
    println!("\nAll nodes ({}):", summary.nodes.len());
    for node in &summary.nodes {
        print_node(node);
    }
}

/// What `pipewire diagnose` prints of a capture's records.
#[cfg(test)]
pub(crate) fn print_diagnosed(records: &[Record]) {
    print_graph(records, &summarize(records));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_records() -> Vec<Record> {
        let dump =
            pipewire::parse_dump(include_str!("../../../tests/fixtures/pw-dump.json")).unwrap();
        records_of(&dump, 9_000)
    }

    #[test]
    fn a_malformed_dump_is_recorded_with_what_was_skipped_and_where() {
        let dump = pipewire::parse_dump(include_str!(
            "../../../tests/fixtures/pw-dump-keyless-members.json"
        ))
        .unwrap();
        let records = records_of(&dump, 9_000);

        // The version, the note, and then every object, the damaged one too.
        assert_eq!(records.len(), 7);
        assert_eq!(records[0].member, "core_version");
        let malformed = &records[1];
        assert_eq!(malformed.member, "dump_malformed");
        assert!(
            malformed
                .field("parse_error")
                .and_then(Native::as_str)
                .is_some_and(|e| e.contains("key must be a string"))
        );
        assert!(matches!(
            malformed.field("objects_read"),
            Some(Native::U64(5))
        ));
        let skipped = malformed
            .field("skipped")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(skipped.len(), 2);
        assert!(matches!(skipped[0].get("line"), Some(Native::U64(82))));
        assert!(matches!(skipped[0].get("object_id"), Some(Native::U64(52))));
        assert_eq!(
            skipped[0].get("object_type").and_then(Native::as_str),
            Some("PipeWire:Interface:Node")
        );
        assert_eq!(skipped[1].get("text").and_then(Native::as_str), Some("[ ]"));

        // The damaged node's record holds what had keys.
        let node = records
            .iter()
            .find(|r| r.field("id").and_then(Native::as_u64) == Some(52));
        assert!(
            node.unwrap()
                .payload
                .at(&["info", "params", "Tag"])
                .is_some()
        );

        // The summary counts objects, and says how many values were skipped.
        let summary = summarize(&records);
        assert_eq!(summary.total_objects, 5);
        assert_eq!(summary.values_skipped_as_malformed, Some(2));
        assert_eq!(summary.nodes.len(), 3);
        assert_eq!(
            summarize(&fixture_records()).values_skipped_as_malformed,
            None
        );
    }

    #[test]
    fn there_is_one_record_per_object_plus_the_version() {
        let records = fixture_records();
        assert_eq!(records.len(), 6);
        assert_eq!(records[0].member, "core_version");
        assert_eq!(records[1].member, "PipeWire:Interface:Core");
        assert_eq!(records[4].member, "PipeWire:Interface:Port");
        assert!(records.iter().all(|r| r.instrument_arrival_ns == 9_000));
        assert!(records.iter().all(|r| r.stamps.len() == 1));
        assert_eq!(records[3].resource.as_ref().map(|r| r.id), Some(52));
    }

    #[test]
    fn an_object_is_kept_verbatim_with_its_own_field_names() {
        let records = fixture_records();
        let node = &records[3];
        assert_eq!(
            node.payload
                .at(&["info", "props", "media.class"])
                .and_then(Native::as_str),
            Some("Video/Source")
        );
        // A parameter the summary never reads is still in the record.
        let formats = node
            .payload
            .at(&["info", "params", "EnumFormat"])
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(
            formats[0].get("format").and_then(Native::as_str),
            Some("BGRx")
        );
        // A JSON null stays a null, and a negative number stays negative.
        assert!(matches!(
            node.payload.at(&["info", "error"]),
            Some(Native::Null)
        ));
        assert!(matches!(
            records[5]
                .payload
                .at(&["info", "props", "node.latency-offset"]),
            Some(Native::I64(-250))
        ));
    }

    #[test]
    fn the_version_comes_from_the_core_object_or_is_recorded_as_not_read() {
        let records = fixture_records();
        assert_eq!(
            records[0].field("version").and_then(Native::as_str),
            Some("1.4.2")
        );

        let no_core = core_version_record(&[serde_json::json!({"id": 1, "type": "X"})], 0);
        assert!(
            no_core
                .field("version")
                .and_then(Native::why_not_read)
                .is_some_and(|reason| reason.contains("no core object"))
        );
        let bare_core = core_version_record(
            &[serde_json::json!({"id": 0, "type": CORE_TYPE, "info": {}})],
            0,
        );
        assert!(
            bare_core
                .field("version")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn the_summary_reads_nodes_from_their_records() {
        let summary = summarize(&fixture_records());
        assert_eq!(summary.core_version.as_deref(), Some("1.4.2"));
        assert_eq!(summary.total_objects, 5);
        assert_eq!(summary.nodes.len(), 3);
        assert_eq!(
            summary.nodes[1],
            NodeLine {
                id: Some(52),
                name: Some("example-screen-cast".to_owned()),
                media_class: Some("Video/Source".to_owned()),
                application_name: Some("example-portal-backend".to_owned()),
                state: Some("running".to_owned()),
                input_ports: Some(0),
                output_ports: Some(1),
            }
        );
        // A node with no media.class has none in the summary, not a default.
        assert_eq!(summary.nodes[0].media_class, None);
    }
}
