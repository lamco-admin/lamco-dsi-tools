//! What a capture holds about audio: The sinks and sources of the `PipeWire`
//! graph, the streams that play into and record from them, the links between
//! them, and which sink and source are the defaults.
//!
//! Audio has no Wayland protocol and no portal. It is a part of the
//! `PipeWire` graph, so everything here is read from the records the
//! `pipewire-graph` dissector wrote from `pw-dump`, each object under the
//! dump's own field names: A node's `media.class` says whether it is a sink,
//! a source or a stream, its `info.state` whether the graph is running it,
//! and its `Format` parameter what it was negotiated to. The default sink and
//! source are entries of the `default` metadata object.

use std::fmt::Write;

use serde::Serialize;

use crate::record::{Native, Record};

pub(crate) const GRAPH: &str = "pipewire-graph";
const NODE: &str = "PipeWire:Interface:Node";
const LINK: &str = "PipeWire:Interface:Link";
const METADATA: &str = "PipeWire:Interface:Metadata";

/// What a node is for, from its `media.class`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    /// `Audio/Sink`: Where sound is played to. `Audio/Duplex` is listed as a
    /// sink and as a source.
    Sink,
    /// `Audio/Source`: Where sound is recorded from.
    Source,
    /// `Stream/Output/Audio`: A program that plays.
    Playback,
    /// `Stream/Input/Audio`: A program that records.
    Recording,
}

/// One audio node, as the dump describes it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct AudioNode {
    /// The record's index in the capture.
    pub record: usize,
    pub id: u64,
    pub name: Option<String>,
    pub media_class: String,
    pub role: Role,
    /// `info.state`, in the daemon's word: `running`, `idle`, `suspended`,
    /// `creating` or `error`.
    pub state: Option<String>,
    /// The negotiated format, when the node has one: Sample format, rate and
    /// channels, as its `Format` parameter gives them.
    pub format: Option<String>,
}

/// A default the metadata names, and the node of that name when the graph
/// holds one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct DefaultNode {
    /// The index of the metadata record.
    pub record: usize,
    /// The metadata key: `default.audio.sink` or `default.audio.source`.
    pub key: String,
    pub name: String,
    /// The node of that name. Absent when the graph holds none.
    pub node: Option<u64>,
    /// What that node is. A default source that names a sink is the sink's
    /// monitor: What is recorded is what the sink plays.
    pub node_role: Option<Role>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct AudioSeen {
    pub nodes: Vec<AudioNode>,
    /// Links whose two ends are both audio nodes: The record indexes.
    pub links: Vec<usize>,
    pub default_sink: Option<DefaultNode>,
    pub default_source: Option<DefaultNode>,
}

impl AudioSeen {
    pub(crate) fn of_role(&self, role: Role) -> impl Iterator<Item = &AudioNode> {
        self.nodes.iter().filter(move |node| node.role == role)
    }
}

fn roles_of(media_class: &str) -> Vec<Role> {
    match media_class {
        "Audio/Sink" => vec![Role::Sink],
        "Audio/Source" | "Audio/Source/Virtual" => vec![Role::Source],
        "Audio/Duplex" => vec![Role::Sink, Role::Source],
        "Stream/Output/Audio" => vec![Role::Playback],
        "Stream/Input/Audio" => vec![Role::Recording],
        _ => Vec::new(),
    }
}

/// A node's negotiated format on one line, from the first entry of its
/// `Format` parameter. Nothing when the node has none, as an idle node has.
fn format_of(record: &Record) -> Option<String> {
    let format = record
        .payload
        .at(&["info", "params", "Format"])
        .and_then(Native::as_list)?
        .first()?;
    let part = |key: &str| format.get(key).map(Native::to_text);
    let mut said = part("format")?;
    if let Some(rate) = part("rate") {
        let _ = write!(said, " {rate} Hz");
    }
    if let Some(channels) = part("channels") {
        let _ = write!(said, " {channels} ch");
    }
    Some(said)
}

/// A default the metadata names: The value is `{"name": "<node name>"}`.
fn default_of(records: &[Record], key: &str, nodes: &[AudioNode]) -> Option<DefaultNode> {
    records.iter().enumerate().find_map(|(index, record)| {
        if record.mechanism_id != GRAPH || record.member != METADATA {
            return None;
        }
        let entry = record
            .field("metadata")
            .and_then(Native::as_list)?
            .iter()
            .find(|entry| entry.get("key").and_then(Native::as_str) == Some(key))?;
        let name = entry.at(&["value", "name"]).and_then(Native::as_str)?;
        // A device of the direction the key is about, when one has the
        // name, and otherwise whatever node has it.
        let wanted = if key.ends_with("sink") {
            Role::Sink
        } else {
            Role::Source
        };
        let named = || {
            nodes
                .iter()
                .filter(|node| node.name.as_deref() == Some(name))
        };
        let node = named()
            .find(|node| node.role == wanted)
            .or_else(|| named().next());
        Some(DefaultNode {
            record: index,
            key: key.to_owned(),
            name: name.to_owned(),
            node: node.map(|node| node.id),
            node_role: node.map(|node| node.role),
        })
    })
}

/// The audio part of a capture's `PipeWire` graph.
pub(crate) fn described(records: &[Record]) -> AudioSeen {
    let mut nodes = Vec::new();
    for (index, record) in records.iter().enumerate() {
        if record.mechanism_id != GRAPH || record.member != NODE {
            continue;
        }
        let props = record.payload.at(&["info", "props"]);
        let Some(media_class) = props
            .and_then(|props| props.get("media.class"))
            .and_then(Native::as_str)
        else {
            continue;
        };
        for role in roles_of(media_class) {
            nodes.push(AudioNode {
                record: index,
                id: record
                    .field("id")
                    .and_then(Native::as_u64)
                    .unwrap_or_default(),
                name: props
                    .and_then(|props| props.get("node.name"))
                    .and_then(Native::as_str)
                    .map(str::to_owned),
                media_class: media_class.to_owned(),
                role,
                state: record
                    .payload
                    .at(&["info", "state"])
                    .and_then(Native::as_str)
                    .map(str::to_owned),
                format: format_of(record),
            });
        }
    }
    let is_audio = |id: Option<u64>| id.is_some_and(|id| nodes.iter().any(|node| node.id == id));
    let links = records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.mechanism_id == GRAPH && record.member == LINK)
        .filter(|(_, record)| {
            let end = |key: &str| record.payload.at(&["info", key]).and_then(Native::as_u64);
            is_audio(end("output-node-id")) && is_audio(end("input-node-id"))
        })
        .map(|(index, _)| index)
        .collect();
    AudioSeen {
        default_sink: default_of(records, "default.audio.sink", &nodes),
        default_source: default_of(records, "default.audio.source", &nodes),
        nodes,
        links,
    }
}

fn node_line(node: &AudioNode) -> String {
    format!(
        "  [record {}] node {} {} ({}): {}{}",
        node.record,
        node.id,
        node.name.as_deref().unwrap_or("(no name)"),
        node.media_class,
        node.state.as_deref().unwrap_or("state not sent"),
        node.format
            .as_ref()
            .map_or_else(String::new, |format| format!(", {format}"))
    )
}

fn default_line(what: &str, default: Option<&DefaultNode>) -> String {
    match default {
        None => format!("Default {what}: The graph's metadata names none"),
        Some(default) => match default.node {
            Some(node) if what == "source" && default.node_role == Some(Role::Sink) => format!(
                "Default {what}: {} (node {node}, which is a sink: Recording from it records \
                 its monitor, which is what the sink plays)",
                default.name
            ),
            Some(node) => format!("Default {what}: {} (node {node})", default.name),
            None => format!(
                "Default {what}: {}, and the graph holds no node of that name",
                default.name
            ),
        },
    }
}

/// The audio part of the graph as text for a person.
pub(crate) fn described_text(seen: &AudioSeen) -> String {
    let mut out = String::new();
    for (role, heading) in [
        (Role::Sink, "Sinks (playback devices)"),
        (Role::Source, "Sources (recording devices)"),
        (Role::Playback, "Streams that play"),
        (Role::Recording, "Streams that record"),
    ] {
        let nodes: Vec<&AudioNode> = seen.of_role(role).collect();
        let _ = writeln!(out, "{heading}: {}", nodes.len());
        for node in nodes {
            let _ = writeln!(out, "{}", node_line(node));
        }
    }
    let _ = writeln!(out, "Links between audio nodes: {}", seen.links.len());
    let _ = writeln!(out, "{}", default_line("sink", seen.default_sink.as_ref()));
    let _ = writeln!(
        out,
        "{}",
        default_line("source", seen.default_source.as_ref())
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Kind;

    fn graph(member: &str, json: &serde_json::Value) -> Record {
        Record::observed_at(
            (GRAPH, "capture.pipewire_graph"),
            member,
            Kind::Snapshot,
            Native::from_json(json),
            1,
        )
    }

    fn node(id: u64, name: &str, class: &str, state: &str) -> Record {
        graph(
            NODE,
            &serde_json::json!({
                "id": id, "type": NODE,
                "info": {"state": state, "props": {"node.name": name, "media.class": class}},
            }),
        )
    }

    fn records() -> Vec<Record> {
        let mut sink = node(48, "alsa_output.analog-stereo", "Audio/Sink", "running");
        if let Native::Map(fields) = &mut sink.payload {
            let info = fields.iter_mut().find(|(key, _)| key == "info").unwrap();
            if let Native::Map(info) = &mut info.1 {
                info.push((
                    "params".to_owned(),
                    Native::from_json(&serde_json::json!({
                        "Format": [{"mediaType": "audio", "format": "S32LE", "rate": 48000, "channels": 2}],
                    })),
                ));
            }
        }
        vec![
            sink,
            node(49, "alsa_input.analog-stereo", "Audio/Source", "suspended"),
            node(71, "example-player", "Stream/Output/Audio", "running"),
            node(80, "gnome-shell", "Video/Source", "idle"),
            graph(
                LINK,
                &serde_json::json!({"id": 90, "info": {"output-node-id": 71, "input-node-id": 48}}),
            ),
            graph(
                LINK,
                &serde_json::json!({"id": 91, "info": {"output-node-id": 80, "input-node-id": 99}}),
            ),
            graph(
                METADATA,
                &serde_json::json!({"id": 30, "props": {"metadata.name": "default"}, "metadata": [
                    {"subject": 0, "key": "default.audio.sink", "value": {"name": "alsa_output.analog-stereo"}},
                    {"subject": 0, "key": "default.audio.source", "value": {"name": "gone-microphone"}},
                ]}),
            ),
        ]
    }

    #[test]
    fn nodes_are_sorted_by_their_media_class_and_video_is_left_out() {
        let seen = described(&records());
        assert_eq!(seen.nodes.len(), 3);
        let sink = seen.of_role(Role::Sink).next().unwrap();
        assert_eq!((sink.id, sink.record), (48, 0));
        assert_eq!(sink.state.as_deref(), Some("running"));
        assert_eq!(sink.format.as_deref(), Some("S32LE 48000 Hz 2 ch"));
        let source = seen.of_role(Role::Source).next().unwrap();
        assert_eq!(source.format, None);
        assert_eq!(seen.of_role(Role::Playback).count(), 1);
        assert_eq!(seen.of_role(Role::Recording).count(), 0);
        // Only the link whose two ends are audio nodes is counted.
        assert_eq!(seen.links, [4]);
    }

    #[test]
    fn a_default_is_tied_to_its_node_only_when_the_graph_holds_one() {
        let seen = described(&records());
        let sink = seen.default_sink.as_ref().unwrap();
        assert_eq!((sink.node, sink.record), (Some(48), 6));
        let source = seen.default_source.as_ref().unwrap();
        assert_eq!(source.name, "gone-microphone");
        assert_eq!(source.node, None);
        let said = described_text(&seen);
        assert!(
            said.contains("Default sink: alsa_output.analog-stereo (node 48)"),
            "{said}"
        );
        assert!(said.contains("holds no node of that name"), "{said}");
        assert!(
            said.contains(
                "node 48 alsa_output.analog-stereo (Audio/Sink): running, S32LE 48000 Hz 2 ch"
            ),
            "{said}"
        );

        let none = described(&[node(1, "x", "Audio/Sink", "idle")]);
        assert!(none.default_sink.is_none());
        assert!(described_text(&none).contains("names none"));

        // A machine with no microphone: The default source names the sink,
        // whose monitor is then what is recorded from.
        let monitor = described(&[
            node(35, "auto_null", "Audio/Sink", "suspended"),
            graph(
                METADATA,
                &serde_json::json!({"id": 30, "metadata": [
                    {"subject": 0, "key": "default.audio.sink", "value": {"name": "auto_null"}},
                    {"subject": 0, "key": "default.audio.source", "value": {"name": "auto_null"}},
                ]}),
            ),
        ]);
        let source = monitor.default_source.as_ref().unwrap();
        assert_eq!(
            (source.node, source.node_role),
            (Some(35), Some(Role::Sink))
        );
        assert!(described_text(&monitor).contains("records its monitor"));
    }

    #[test]
    fn a_duplex_node_is_a_sink_and_a_source() {
        let seen = described(&[node(5, "headset", "Audio/Duplex", "idle")]);
        assert_eq!(seen.of_role(Role::Sink).count(), 1);
        assert_eq!(seen.of_role(Role::Source).count(), 1);
    }
}
