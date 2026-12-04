//! The audio function: Playback and recording, read from the `PipeWire`
//! graph.
//!
//! Audio has no Wayland protocol and no portal, so there is nothing to
//! advertise it: What the graph holds is what there is. A sink is where sound
//! is played to and a source where it is recorded from. A device the graph is
//! running is working, one that is idle or suspended is present, and a graph
//! that was read and holds none is absent.
//!
//! Two more mechanisms exercise playback, and what they recorded decides the
//! playback route where a capture holds it. The stream on a sink's monitor
//! shows the route working when buffers arrived on it, and broken when it was
//! connected and none did, or when it was told how many markers to expect
//! and heard fewer. The stream that plays the marker shows it working when
//! the graph took the marker's buffers, and broken when the stream failed.
//! Whether what was played was heard takes both captures, which is `dsitell
//! audio`; one capture says only what its own stream saw.

use super::{Function, FunctionHealth, Looked, Raised, Route, State, Statement, View};
use crate::capture::OutcomeStatus;
use crate::lens::audio::{self, AudioNode, AudioSeen, DefaultNode, Role};
use crate::lens::audio_loop::{self, StreamSeen};

const GRAPH: &str = audio::GRAPH;

/// One direction's route: The devices of that role, and the default.
fn device_route(
    view: &View<'_>,
    seen: &AudioSeen,
    raised: &mut Raised,
    (id, name, role, default): (&'static str, &'static str, Role, Option<&DefaultNode>),
) -> Route {
    let mut statements = Vec::new();
    let what = if role == Role::Sink { "sink" } else { "source" };
    let state = match view.looked(GRAPH) {
        Looked::Ran => {
            let devices: Vec<&AudioNode> = seen.of_role(role).collect();
            let state = devices_state(&devices, what, &mut statements);
            match default {
                Some(default) if default.node.is_none() => {
                    let dangling = Statement::on_records(
                        format!(
                            "the default {what} is set to `{}`, and the graph holds no node of \
                             that name",
                            default.name
                        ),
                        vec![default.record],
                    );
                    raised.raise("AUDIO-002", dangling.clone());
                    statements.push(dangling);
                }
                Some(default) if role == Role::Source && default.node_role == Some(Role::Sink) => {
                    statements.push(Statement::on_records(
                        format!(
                            "the default source is `{}`, which is a sink: Recording from it \
                             records its monitor, which is what the sink plays",
                            default.name
                        ),
                        vec![default.record],
                    ));
                }
                Some(default) => statements.push(Statement::on_records(
                    format!("the default {what} is `{}`", default.name),
                    vec![default.record],
                )),
                None => statements.push(Statement::on_dissector(
                    format!("the graph's metadata names no default {what}"),
                    GRAPH,
                )),
            }
            if state == State::Absent && role == Role::Sink {
                raised.raise(
                    "AUDIO-001",
                    Statement {
                        text: "the PipeWire graph was read and holds no audio sink".to_owned(),
                        records: view.indexes(GRAPH),
                        dissectors: vec![GRAPH.to_owned()],
                    },
                );
            }
            state
        }
        // A failure of pw-dump has its own finding, and says nothing about
        // whether the machine has sound.
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut | OutcomeStatus::Refused,
            ..
        }
        | Looked::FellShort { .. }
        | Looked::CutShort
        | Looked::NotListed => {
            statements.push(view.why_not(GRAPH));
            State::NotExamined
        }
    };
    Route {
        id,
        name,
        state,
        has_dissector: true,
        statements,
    }
}

/// The state the devices of one direction show: Working when the graph is
/// running one, broken when one is in its error state, present otherwise.
fn devices_state(devices: &[&AudioNode], what: &str, statements: &mut Vec<Statement>) -> State {
    if devices.is_empty() {
        statements.push(Statement::on_dissector(
            format!("the graph was read and holds no audio {what}"),
            GRAPH,
        ));
        return State::Absent;
    }
    let in_state = |wanted: &str| -> Vec<&&AudioNode> {
        devices
            .iter()
            .filter(|node| node.state.as_deref() == Some(wanted))
            .collect()
    };
    let named = |nodes: &[&&AudioNode]| -> String {
        nodes
            .iter()
            .map(|node| node.name.as_deref().unwrap_or("(no name)"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let failing = in_state("error");
    if !failing.is_empty() {
        statements.push(Statement::on_records(
            format!("in the state `error`: {}", named(&failing)),
            failing.iter().map(|node| node.record).collect(),
        ));
        return State::Broken;
    }
    let running = in_state("running");
    if !running.is_empty() {
        statements.push(Statement::on_records(
            format!(
                "{} {what}(s), and the graph is running: {}",
                devices.len(),
                running
                    .iter()
                    .map(|node| format!(
                        "{}{}",
                        node.name.as_deref().unwrap_or("(no name)"),
                        node.format
                            .as_ref()
                            .map_or_else(String::new, |format| format!(" ({format})"))
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            devices.iter().map(|node| node.record).collect(),
        ));
        return State::Working;
    }
    statements.push(Statement::on_records(
        format!(
            "{} {what}(s), none of which the graph is running: {}",
            devices.len(),
            devices
                .iter()
                .map(|node| format!(
                    "{} ({})",
                    node.name.as_deref().unwrap_or("(no name)"),
                    node.state.as_deref().unwrap_or("state not sent")
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        devices.iter().map(|node| node.record).collect(),
    ));
    State::Present
}

/// The node a stream was linked to, in words, or what it was pointed at
/// when no link was recorded.
fn linked_to(stream: &StreamSeen) -> String {
    match stream.peers.first() {
        Some(peer) => format!(
            "node {}{}",
            peer.node,
            peer.name
                .as_deref()
                .map_or_else(String::new, |name| format!(" (`{name}`)"))
        ),
        None => stream.node_asked.as_deref().map_or_else(
            || "the default sink".to_owned(),
            |node| format!("node {node}"),
        ),
    }
}

/// The records a statement about a stream rests on: Where it was connected
/// and linked, and its first and last buffer.
fn stream_records(stream: &StreamSeen) -> Vec<usize> {
    stream
        .connect_record
        .into_iter()
        .chain(stream.peers.iter().map(|peer| peer.record))
        .chain(stream.chosen_record)
        .chain(
            stream
                .buffer_records
                .into_iter()
                .flat_map(|(first, last)| [first, last]),
        )
        .collect()
}

/// A stream mechanism that was reached and went wrong, as the statement of
/// it. A command the limit ended, and a session with no daemon to connect
/// to, say nothing about whether sound plays.
fn stream_failure(view: &View<'_>, mechanism: &str, raised: &mut Raised) -> Option<Statement> {
    let failed = matches!(
        view.looked(mechanism),
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut,
            ..
        }
    );
    failed.then(|| {
        let failure = view.why_not(mechanism);
        raised.raise("AUDIO-003", failure.clone());
        failure
    })
}

/// What the stream on a sink's monitor shows of playback: Nothing when the
/// capture holds none, working when buffers arrived, broken when none did or
/// fewer markers were heard than the watcher was told to expect.
fn monitor_observed(
    view: &View<'_>,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> Option<State> {
    if let Some(failure) = stream_failure(view, audio_loop::MONITOR, raised) {
        statements.push(failure);
        return Some(State::Broken);
    }
    match view.looked(audio_loop::MONITOR) {
        Looked::Ran => {}
        Looked::CutShort => {
            statements.push(view.why_not(audio_loop::MONITOR));
            return None;
        }
        _ => return None,
    }
    let seen = audio_loop::listened(&view.capture.records);
    let stream = &seen.stream;
    if stream.buffers == 0 {
        let silent = Statement {
            text: format!(
                "a stream on the monitor of {} went through the states [{}] and no buffer \
                 arrived on it{}",
                linked_to(stream),
                stream.states.join(", "),
                stream
                    .error
                    .as_deref()
                    .map_or_else(String::new, |error| format!(": {error}"))
            ),
            records: view.indexes(audio_loop::MONITOR),
            dissectors: vec![audio_loop::MONITOR.to_owned()],
        };
        raised.raise("AUDIO-004", silent.clone());
        statements.push(silent);
        return Some(State::Broken);
    }
    statements.push(Statement::on_records(
        format!(
            "a stream on the monitor of {} delivered {} buffer(s), {} frames{}",
            linked_to(stream),
            stream.buffers,
            stream.frames,
            stream
                .chosen
                .as_ref()
                .map_or_else(String::new, |format| format!(
                    ", as {}",
                    audio_loop::format_text(format)
                ))
        ),
        stream_records(stream),
    ));
    let detector: Vec<usize> = seen.detector_record.into_iter().collect();
    let heard: Vec<usize> = seen.heard.iter().map(|heard| heard.record).collect();
    if let Some(why) = &seen.not_listening {
        statements.push(Statement::on_records(
            format!("its samples were not searched for the marker: {why}"),
            detector.clone(),
        ));
    } else if !heard.is_empty() {
        statements.push(Statement::on_records(
            format!(
                "the marker was found {} time(s) in what the sink played",
                heard.len()
            ),
            heard.clone(),
        ));
    }
    let short_of = seen
        .expected
        .filter(|expected| (heard.len() as u64) < *expected);
    if let Some(expected) = short_of {
        let missed = Statement::on_records(
            format!(
                "the watcher was told to expect {expected} marker(s) and found {} in what the \
                 sink played",
                heard.len()
            ),
            detector.into_iter().chain(heard).collect(),
        );
        raised.raise("AUDIO-005", missed.clone());
        statements.push(missed);
        return Some(State::Broken);
    }
    Some(State::Working)
}

/// What the stream that plays the marker shows of playback: Nothing when
/// the capture holds none, working when the graph took the buffers of every
/// marker, broken when the driver failed.
fn play_observed(
    view: &View<'_>,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> Option<State> {
    if let Some(failure) = stream_failure(view, audio_loop::PLAY, raised) {
        statements.push(failure);
        return Some(State::Broken);
    }
    match view.looked(audio_loop::PLAY) {
        Looked::Ran => {}
        Looked::CutShort => {
            statements.push(view.why_not(audio_loop::PLAY));
            return None;
        }
        _ => return None,
    }
    let run = audio_loop::play_run(&view.capture.records);
    if run.played.is_empty() {
        statements.push(Statement::on_dissector(
            "the driver ran, and its records hold no marker played",
            audio_loop::PLAY,
        ));
        return None;
    }
    statements.push(Statement::on_records(
        format!(
            "the marker was played {} time(s) into {}: The graph asked the stream for {} \
             buffer(s) and took {} frames; whether it was heard is in the capture of a stream \
             on the sink's monitor",
            run.played.len(),
            linked_to(&run.stream),
            run.stream.buffers,
            run.stream.frames
        ),
        stream_records(&run.stream)
            .into_iter()
            .chain(run.played.iter().map(|played| played.record))
            .collect(),
    ));
    Some(State::Working)
}

/// The playback route's state with what the two streams showed taken in: A
/// stream that failed breaks it, and one that worked makes it work, whatever
/// the graph's own records said of the sinks.
fn with_streams(graph: State, streams: [Option<State>; 2]) -> State {
    if streams.contains(&Some(State::Broken)) {
        State::Broken
    } else if streams.contains(&Some(State::Working)) && graph != State::Broken {
        State::Working
    } else {
        graph
    }
}

pub(super) fn assess(view: &View<'_>, raised: &mut Raised) -> FunctionHealth {
    let seen = audio::described(&view.capture.records);
    let mut routes = vec![
        device_route(
            view,
            &seen,
            raised,
            (
                "pipewire_playback",
                "PipeWire sinks (playback)",
                Role::Sink,
                seen.default_sink.as_ref(),
            ),
        ),
        device_route(
            view,
            &seen,
            raised,
            (
                "pipewire_recording",
                "PipeWire sources (recording)",
                Role::Source,
                seen.default_source.as_ref(),
            ),
        ),
    ];
    let playback = &mut routes[0];
    let streams = [
        monitor_observed(view, raised, &mut playback.statements),
        play_observed(view, raised, &mut playback.statements),
    ];
    playback.state = with_streams(playback.state, streams);

    let mut statements = Vec::new();
    if view.ran(GRAPH) {
        let streams: Vec<&AudioNode> = seen
            .of_role(Role::Playback)
            .chain(seen.of_role(Role::Recording))
            .collect();
        if !streams.is_empty() {
            statements.push(Statement::on_records(
                format!(
                    "{} program stream(s) play or record, over {} link(s) between audio nodes",
                    streams.len(),
                    seen.links.len()
                ),
                streams
                    .iter()
                    .map(|node| node.record)
                    .chain(seen.links.iter().copied())
                    .collect(),
            ));
        }
    }
    // Playback decides: A machine with a sink and no microphone has audio.
    // A source that is broken is still a failure.
    let state = match (routes[0].state, routes[1].state) {
        (_, State::Broken) | (State::Broken, _) => State::Broken,
        (State::Absent, recording) if recording != State::Absent => recording,
        (playback, _) => playback,
    };
    FunctionHealth {
        function: Function::Audio,
        name: Function::Audio.label(),
        state,
        statements,
        routes,
    }
}
