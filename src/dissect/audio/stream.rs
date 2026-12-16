//! `dsisee audio stream`: Listen on a sink's monitor and record the stream.
//!
//! The command connects a capture stream to the monitor of a sink, which is
//! what the sink plays, and records it for a window: The format it offered
//! and the one the stream settled on, each change of state, the link the
//! session manager made, and each buffer with the time it arrived and the
//! stream's own time report. It plays nothing, and no sound is stored: The
//! samples pass through the marker's detector and are let go. What the
//! detector finds is recorded, one record for each marker, with the frame it
//! is at and the time worked out for it.
//!
//! The client links libpipewire, so the command does its work only in a
//! build with the `pipewire` feature. In any other it is there, takes the
//! same arguments, and ends as not available, naming the feature.

/// Arguments for `audio stream`.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct AudioStreamArgs {
    /// How long to listen, in seconds
    #[arg(short, long, value_name = "SECONDS", default_value_t = 10)]
    pub duration: u64,

    /// The sink to listen on, by node id or node name (default: The default sink)
    #[arg(long, value_name = "NODE")]
    pub node: Option<String>,

    /// How many markers to expect; hearing fewer is a failure
    #[arg(long, value_name = "COUNT")]
    pub expect: Option<u32>,

    /// The buffer size to ask the graph for, in frames (default: The graph's own)
    #[arg(long, value_name = "FRAMES")]
    pub latency: Option<u32>,
}

/// Why a build without the client connects no stream.
#[cfg(not(feature = "pipewire"))]
const NO_CLIENT: &str = "`audio stream` is not available in this build: It has no PipeWire \
                         client, which is the `pipewire` cargo feature and links libpipewire. \
                         The feature is in `full` and not in `portable`";

/// `audio stream` in a build with no client: Not available, and why. It is
/// awaited like the command of a build that has one, and has nothing to wait
/// on.
#[cfg(not(feature = "pipewire"))]
pub(crate) fn run(
    _tool: &'static str,
    _args: &AudioStreamArgs,
    _sink: &crate::capture::CaptureSink,
    _bounds: &crate::cli::Bounds,
) -> std::future::Ready<anyhow::Result<()>> {
    std::future::ready(Err(crate::fault::Fault::not_available(NO_CLIENT).into()))
}

#[cfg(feature = "pipewire")]
pub(crate) use with_client::{fault_of, run};

/// The smallest and the largest buffer size that may be asked for, in
/// frames. The graph has limits of its own and holds a stream to them.
#[cfg(feature = "pipewire")]
pub(crate) const LATENCY_RANGE_FRAMES: (u32, u32) = (16, 8192);

/// Why a buffer size is not one that is asked for.
#[cfg(feature = "pipewire")]
pub(crate) fn latency_refused(frames: Option<u32>) -> Option<String> {
    let (least, most) = LATENCY_RANGE_FRAMES;
    frames
        .filter(|frames| !(least..=most).contains(frames))
        .map(|frames| format!("--latency {frames} is outside {least} to {most} frames"))
}

/// Resolve when the command's window is cut short.
#[cfg(feature = "pipewire")]
pub(crate) async fn cut_short(window: &crate::cli::RequestedWindow) {
    while !window.is_cut() {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[cfg(all(test, not(feature = "pipewire")))]
mod without_client {
    use clap::Parser;

    use super::{AudioStreamArgs, run};
    use crate::capture::CaptureSink;
    use crate::cli::{Bounds, GlobalFlags};
    use crate::fault::{Fault, FaultKind};

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        flags: GlobalFlags,
        #[command(flatten)]
        args: AudioStreamArgs,
    }

    #[tokio::test]
    async fn a_build_with_no_client_takes_the_arguments_and_ends_as_not_available() {
        let line = Line::try_parse_from(["stream", "--duration", "5", "--expect", "3"]).unwrap();
        let sink = CaptureSink {
            json: false,
            out: None,
            shareable: false,
        };
        let error = run("dsisee", &line.args, &sink, &Bounds::of(&line.flags))
            .await
            .unwrap_err();
        let fault = error.downcast_ref::<Fault>().unwrap();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("`pipewire` cargo feature"));
        assert!(fault.message.contains("`audio stream`"));
    }
}

#[cfg(feature = "pipewire")]
mod with_client {
    use std::sync::Arc;
    use std::time::Duration;

    use anyhow::Result;
    use serde::Serialize;

    use super::{AudioStreamArgs, cut_short, latency_refused};
    use crate::capture::{CaptureSink, Gates};
    use crate::cli::{Bounds, ReportedShortfall, RequestedWindow};
    use crate::dissect::audio::marker;
    use crate::dissect::audio::stream_members::{self, AudioMember, MONITOR, Session};
    use crate::dissector::{self, Descriptor, Dissector, FellShort};
    use crate::lens::audio_loop::{self, Listened};
    use crate::lens::health::{self, Function, FunctionHealth};
    use crate::record::Record;
    use crate::timing::monotonic_now_ns;
    use crate::transport::Fault;
    use crate::transport::audio_stream::{self, Aim};

    /// The stream on a sink's monitor, as a dissector. It asks nobody and
    /// needs no privilege, and it changes no setting: It is one more stream
    /// in the graph for as long as it listens.
    struct MonitorStream {
        descriptor: Descriptor,
        aim: Aim,
        duration: Duration,
        expect: Option<u32>,
        window: Arc<RequestedWindow>,
    }

    /// How a stream that ended by something other than its window ended, as
    /// the fault the dissector falls short with.
    pub(crate) fn fault_of(session: &Session) -> Option<Fault> {
        session.seen.iter().find_map(|seen| match &seen.member {
            AudioMember::Closed { how, detail } => Some(Fault::failed(format!(
                "the stream ended ({how}){}",
                detail
                    .as_deref()
                    .map_or_else(String::new, |detail| format!(": {detail}"))
            ))),
            AudioMember::CoreError {
                id: 0,
                res,
                message,
                ..
            } => Some(Fault::failed(format!(
                "the PipeWire connection reported an error ({res}): {message}"
            ))),
            _ => None,
        })
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for MonitorStream {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
            // PipeWire's loop blocks, and its objects stay on the thread that
            // made them, so the stream has a thread of its own.
            let (stopper, stop) = audio_stream::stop_channel();
            let (aim, duration) = (self.aim.clone(), self.duration);
            let mut listening =
                tokio::task::spawn_blocking(move || audio_stream::listen(&aim, duration, stop));
            // The listening is the window the command was asked for. A command
            // that is ended from outside ends the stream here, with what was
            // recorded until then.
            let open = self.window.open(self.duration);
            let mut told_to_end = false;
            let listened = loop {
                tokio::select! {
                    listened = &mut listening => break listened,
                    () = cut_short(&self.window), if !told_to_end => {
                        told_to_end = true;
                        stopper.end_now();
                    }
                }
            };
            drop(open);
            let session = listened.map_err(|error| {
                Fault::failed(format!("the audio stream's thread did not finish: {error}"))
            })??;

            let mut records = stream_members::records_of(MONITOR, &session);
            records.push(stream_members::detector_record(
                session.detections.as_ref(),
                self.expect,
                monotonic_now_ns(),
            ));
            records.extend(stream_members::detected_records(&session, marker::RATE));
            match fault_of(&session) {
                Some(fault) => Err(FellShort::after(records, fault)),
                None => Ok(records),
            }
        }
    }

    fn monitor_stream(args: &AudioStreamArgs, window: Arc<RequestedWindow>) -> MonitorStream {
        MonitorStream {
            descriptor: Descriptor {
                mechanism_id: MONITOR.0,
                function: "audio",
                transport: "pipewire",
                observability: "first-party",
                finding_prefix: MONITOR.1,
                gates: Gates::NONE,
            },
            aim: Aim {
                node: args.node.clone(),
                latency_frames: args.latency,
            },
            duration: Duration::from_secs(args.duration),
            expect: args.expect,
            window,
        }
    }

    /// The command's summary: What the stream's records hold, and the audio
    /// function as the health summary gives it for this capture.
    #[derive(Serialize)]
    struct StreamDocument<'a> {
        stream: &'a Listened,
        audio: &'a FunctionHealth,
    }

    /// Why a run that recorded is still a failure of the command: No buffer
    /// arrived, or fewer markers were heard than it was told to expect.
    fn shortfall(seen: &Listened) -> Option<Fault> {
        if seen.stream.buffers == 0 {
            return Some(Fault::failed(
                "the stream was connected and no buffer arrived on it. The capture holds the \
                 states it went through",
            ));
        }
        let heard = seen.heard.len() as u64;
        seen.expected
            .filter(|expected| heard < *expected)
            .map(|expected| {
                Fault::failed(format!(
                    "{expected} marker(s) were expected and {heard} were heard"
                ))
            })
    }

    /// `audio stream`: Listen, write the capture, and say what arrived.
    pub(crate) async fn run(
        tool: &'static str,
        args: &AudioStreamArgs,
        sink: &CaptureSink,
        bounds: &Bounds,
    ) -> Result<()> {
        if let Some(why) = latency_refused(args.latency) {
            clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
        }
        if !sink.json {
            println!("=== Audio stream on a sink's monitor ===");
            println!(
                "Listening on {} for {} seconds. Nothing is played and no sound is stored.\n",
                args.node.as_deref().map_or_else(
                    || "the default sink".to_owned(),
                    |node| format!("node {node}")
                ),
                args.duration
            );
        }
        let mut stream = monitor_stream(args, Arc::clone(&bounds.window));
        let budget = bounds.working_time();
        let taken = dissector::capture_within(tool, &mut stream, &budget)
            .await
            .or_fault()?;
        let summary = health::interpret(&taken.capture);
        let Some(function) = summary
            .functions
            .iter()
            .find(|function| function.function == Function::Audio)
        else {
            anyhow::bail!("the health summary holds no audio function");
        };
        let seen = audio_loop::listened(&taken.capture.records);
        let document = StreamDocument {
            stream: &seen,
            audio: function,
        };
        if !sink.emit(&taken.capture.with_summary(&document))? {
            print!("{}", audio_loop::listened_text(&seen));
            println!();
            print!("{}", health::function_text(function));
            println!(
                "\nPair this capture with a driver's, with `dsitell audio <dsido audio play \
                 capture> <this capture>`."
            );
        }
        if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
            eprintln!("{note}");
        }
        taken.verdict()?;
        shortfall(&seen).map_or(Ok(()), |fault| Err(ReportedShortfall(fault).into()))
    }

    #[cfg(test)]
    mod tests {
        use clap::Parser;

        use super::*;
        use crate::fault::FaultKind;
        use crate::lens::audio_loop::sample;
        use crate::record::Native;

        fn args(line: &[&str]) -> AudioStreamArgs {
            AudioStreamArgs::try_parse_from(std::iter::once(&"stream").chain(line)).unwrap()
        }

        #[test]
        fn the_stream_dissector_declares_no_gate_and_takes_its_aim_from_the_arguments() {
            let stream = monitor_stream(
                &args(&[
                    "--node",
                    "57",
                    "--latency",
                    "256",
                    "--expect",
                    "5",
                    "-d",
                    "20",
                ]),
                Arc::default(),
            );
            let descriptor = stream.descriptor();
            assert_eq!(descriptor.mechanism_id, "audio-monitor-stream");
            assert_eq!(descriptor.function, "audio");
            assert_eq!(descriptor.gates, Gates::NONE);
            assert_eq!(stream.aim.node.as_deref(), Some("57"));
            assert_eq!(stream.aim.latency_frames, Some(256));
            assert_eq!(stream.expect, Some(5));
            assert_eq!(stream.duration, Duration::from_secs(20));

            let default = monitor_stream(&args(&[]), Arc::default());
            assert_eq!(default.duration, Duration::from_secs(10));
            assert!(default.aim.node.is_none() && default.expect.is_none());
        }

        #[test]
        fn a_buffer_size_outside_the_range_is_refused() {
            assert!(latency_refused(None).is_none());
            assert!(latency_refused(Some(256)).is_none());
            assert!(latency_refused(Some(8)).unwrap().contains("16 to 8192"));
            assert!(latency_refused(Some(100_000)).is_some());
        }

        #[test]
        fn a_stream_that_ended_in_an_error_is_a_fault_with_what_pipewire_said() {
            let ended = Session {
                node_id: None,
                seen: vec![stream_members::Seen {
                    arrival_ns: 1,
                    member: AudioMember::Closed {
                        how: "stream_error",
                        detail: Some("no target node available".to_owned()),
                    },
                }],
                detections: None,
            };
            let fault = fault_of(&ended).unwrap();
            assert_eq!(fault.kind, FaultKind::Failed);
            assert!(fault.message.contains("stream_error"));
            assert!(fault.message.contains("no target node available"));
            assert!(fault_of(&Session::default()).is_none());
        }

        #[test]
        fn no_buffer_and_fewer_markers_than_expected_each_fail_the_command() {
            let t0 = 5_000_000 * sample::MS;
            let mut watch = sample::watched(2, t0, sample::MS, 48);
            assert!(shortfall(&audio_loop::listened(&watch)).is_none());

            watch.retain(|record| record.member != "detector");
            watch.push(sample::detector(Native::Bool(true), Some(3)));
            let short = shortfall(&audio_loop::listened(&watch)).unwrap();
            assert!(
                short
                    .message
                    .contains("3 marker(s) were expected and 2 were heard")
            );

            watch.retain(|record| record.member != "buffer");
            let silent = shortfall(&audio_loop::listened(&watch)).unwrap();
            assert!(silent.message.contains("no buffer arrived"));
        }
    }
}
