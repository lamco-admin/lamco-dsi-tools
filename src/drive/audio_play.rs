//! `dsido audio play`: Play a marked sound into a sink.
//!
//! The command plays the marker of `dissect::audio::marker`, a short and
//! faint pseudo-random sound a detector can place to the sample, into a sink,
//! once or several times, and records what it did: The format its stream
//! offered and settled on, each buffer the graph asked for with when it was
//! asked and when the buffer was handed back, the frame each marker begins
//! at, and the delay the stream reported for itself at that moment. `dsisee
//! audio stream`, listening on the same sink's monitor, records when each
//! marker arrived, and `dsitell audio` pairs the two.
//!
//! This changes the machine: A sound comes out of whatever the sink is. That
//! is why the command is here and not in `dsisee`.
//!
//! The client links libpipewire, so the command does its work only in a
//! build with the `pipewire` feature. In any other it is there, takes the
//! same arguments, and ends as not available, naming the feature.

use crate::dissect::audio::marker;

/// Arguments for `audio play`.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct AudioPlayArgs {
    /// The sink to play into, by node id or node name (default: The default sink)
    #[arg(long, value_name = "NODE")]
    pub node: Option<String>,

    /// The marker's level, in dB relative to full scale (0 is full scale)
    #[arg(
        long,
        value_name = "DBFS",
        default_value_t = marker::DEFAULT_LEVEL_DBFS,
        allow_negative_numbers = true
    )]
    pub level: f64,

    /// How many markers to play
    #[arg(long, value_name = "COUNT", default_value_t = 1)]
    pub repeat: u32,

    /// From the start of one marker to the start of the next, in milliseconds
    #[arg(long, value_name = "MILLISECONDS", default_value_t = 1000)]
    pub interval_ms: u64,

    /// Silence before the first marker, in milliseconds
    #[arg(long, value_name = "MILLISECONDS", default_value_t = 500)]
    pub lead_ms: u64,

    /// Silence after the last marker, in milliseconds
    #[arg(long, value_name = "MILLISECONDS", default_value_t = 500)]
    pub tail_ms: u64,

    /// The buffer size to ask the graph for, in frames (default: The graph's own)
    #[arg(long, value_name = "FRAMES")]
    pub latency: Option<u32>,
}

/// Why a build without the client plays nothing.
#[cfg(not(feature = "pipewire"))]
const NO_CLIENT: &str = "`audio play` is not available in this build: It has no PipeWire client, \
                         which is the `pipewire` cargo feature and links libpipewire. The \
                         feature is in `full` and not in `portable`";

/// `audio play` in a build with no client: Not available, and why. It is
/// awaited like the command of a build that has one, and has nothing to wait
/// on.
#[cfg(not(feature = "pipewire"))]
pub(crate) fn run(
    _args: &AudioPlayArgs,
    _sink: &crate::capture::CaptureSink,
    _bounds: &crate::cli::Bounds,
) -> std::future::Ready<anyhow::Result<()>> {
    std::future::ready(Err(crate::fault::Fault::not_available(NO_CLIENT).into()))
}

#[cfg(feature = "pipewire")]
pub(crate) use with_client::run;

#[cfg(all(test, not(feature = "pipewire")))]
mod without_client {
    use clap::Parser;

    use super::{AudioPlayArgs, run};
    use crate::capture::CaptureSink;
    use crate::cli::{Bounds, GlobalFlags};
    use crate::fault::{Fault, FaultKind};

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        flags: GlobalFlags,
        #[command(flatten)]
        args: AudioPlayArgs,
    }

    #[tokio::test]
    async fn a_build_with_no_client_takes_the_arguments_and_ends_as_not_available() {
        let line = Line::try_parse_from(["play", "--level", "-60", "--repeat", "5"]).unwrap();
        let sink = CaptureSink {
            json: false,
            out: None,
            shareable: false,
        };
        let error = run(&line.args, &sink, &Bounds::of(&line.flags))
            .await
            .unwrap_err();
        let fault = error.downcast_ref::<Fault>().unwrap();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("`pipewire` cargo feature"));
        assert!(fault.message.contains("`audio play`"));
    }
}

#[cfg(feature = "pipewire")]
mod with_client {
    use std::sync::Arc;
    use std::time::Duration;

    use anyhow::Result;
    use serde::Serialize;

    use super::AudioPlayArgs;
    use crate::capture::{CaptureSink, Gates};
    use crate::cli::{Bounds, RequestedWindow};
    use crate::dissect::audio::marker::{self, Playhead, Schedule};
    use crate::dissect::audio::stream::{cut_short, fault_of, latency_refused};
    use crate::dissect::audio::stream_members::{self, AudioMember, PLAY, PlayPlan, Session};
    use crate::dissector::{self, Descriptor, Dissector, FellShort};
    use crate::lens::audio_loop::{self, PlayRun};
    use crate::lens::health::{self, Function, FunctionHealth};
    use crate::record::Record;
    use crate::timing::monotonic_now_ns;
    use crate::transport::Fault;
    use crate::transport::audio_stream::{self, Aim};

    /// The most markers one run plays, and the longest any of its three
    /// times may be, in milliseconds.
    const MOST_MARKERS: u32 = 1000;
    const LONGEST_MS: u64 = 60_000;

    fn frames_of(ms: u64) -> u64 {
        ms * u64::from(marker::RATE) / 1000
    }

    /// What the command line asks for, as what is played, or why it is not
    /// something this command plays.
    fn plan_of(args: &AudioPlayArgs) -> Result<PlayPlan, String> {
        if let Some(why) = marker::level_refused(args.level) {
            return Err(why);
        }
        if let Some(why) = latency_refused(args.latency) {
            return Err(why);
        }
        if !(1..=MOST_MARKERS).contains(&args.repeat) {
            return Err(format!(
                "--repeat {} is outside 1 to {MOST_MARKERS}",
                args.repeat
            ));
        }
        for (flag, ms) in [
            ("--interval-ms", args.interval_ms),
            ("--lead-ms", args.lead_ms),
            ("--tail-ms", args.tail_ms),
        ] {
            if ms > LONGEST_MS {
                return Err(format!("{flag} {ms} is more than {LONGEST_MS}"));
            }
        }
        let schedule = Schedule {
            lead_frames: frames_of(args.lead_ms),
            interval_frames: frames_of(args.interval_ms),
            repeat: args.repeat,
            tail_frames: frames_of(args.tail_ms),
        };
        if schedule.interval_frames < Schedule::SHORTEST_INTERVAL_FRAMES {
            return Err(format!(
                "--interval-ms {} is shorter than two markers, which are {} frames, {} ms: The \
                 watcher could not tell one marker's end from the next one's start",
                args.interval_ms,
                Schedule::SHORTEST_INTERVAL_FRAMES,
                Schedule::SHORTEST_INTERVAL_FRAMES * 1000 / u64::from(marker::RATE) + 1
            ));
        }
        Ok(PlayPlan {
            level_dbfs: args.level,
            schedule,
        })
    }

    /// How long a run takes when the graph asks for its buffers without a
    /// pause.
    fn length_of(schedule: &Schedule) -> Duration {
        Duration::from_nanos(
            u64::try_from(u128::from(schedule.frames()) * 1_000_000_000 / u128::from(marker::RATE))
                .unwrap_or(u64::MAX),
        )
    }

    /// The stream that plays the marker, as the driver the capture lists. It
    /// asks nobody and needs no privilege, and it makes a sound.
    struct MarkerPlayer {
        descriptor: Descriptor,
        aim: Aim,
        plan: PlayPlan,
        window: Arc<RequestedWindow>,
    }

    /// How many markers of the run began, by the records of the buffers.
    fn markers_begun(session: &Session) -> u32 {
        let begun = session
            .seen
            .iter()
            .filter(|seen| {
                matches!(
                    &seen.member,
                    AudioMember::Played(buffer)
                        if buffer.marker.is_some_and(|part| part.marker_frame == 0)
                )
            })
            .count();
        u32::try_from(begun).unwrap_or(u32::MAX)
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for MarkerPlayer {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
            let mut records = vec![stream_members::plan_record(
                &self.plan,
                self.aim.node.as_deref(),
                monotonic_now_ns(),
            )];
            let length = length_of(&self.plan.schedule);
            let (stopper, stop) = audio_stream::stop_channel();
            let aim = self.aim.clone();
            let playhead = Playhead::new(self.plan.schedule, self.plan.level_dbfs);
            let mut playing = tokio::task::spawn_blocking(move || {
                audio_stream::play(&aim, playhead, length, stop)
            });
            // The run is the window the command was asked for. A command that
            // is ended from outside ends the stream here, with what was
            // written until then.
            let open = self.window.open(length);
            let mut told_to_end = false;
            let played = loop {
                tokio::select! {
                    played = &mut playing => break played,
                    () = cut_short(&self.window), if !told_to_end => {
                        told_to_end = true;
                        stopper.end_now();
                    }
                }
            };
            drop(open);
            let session = match played {
                Ok(Ok(session)) => session,
                Ok(Err(fault)) => return Err(FellShort::after(records, fault)),
                Err(error) => {
                    return Err(FellShort::after(
                        records,
                        Fault::failed(format!("the audio stream's thread did not finish: {error}")),
                    ));
                }
            };
            records.extend(stream_members::records_of(PLAY, &session));
            let begun = markers_begun(&session);
            let wanted = self.plan.schedule.repeat;
            let fault = fault_of(&session).or_else(|| {
                (begun < wanted && !self.window.is_cut()).then(|| {
                    Fault::failed(format!(
                        "{begun} of {wanted} marker(s) were played before the stream ended"
                    ))
                })
            });
            match fault {
                Some(fault) => Err(FellShort::after(records, fault)),
                None => Ok(records),
            }
        }
    }

    fn marker_player(
        args: &AudioPlayArgs,
        plan: PlayPlan,
        window: Arc<RequestedWindow>,
    ) -> MarkerPlayer {
        MarkerPlayer {
            descriptor: Descriptor {
                mechanism_id: PLAY.0,
                function: "audio",
                transport: "pipewire",
                observability: "first-party",
                finding_prefix: PLAY.1,
                gates: Gates {
                    permission_dialog: false,
                    needs_privilege: false,
                    side_effects: true,
                },
            },
            aim: Aim {
                node: args.node.clone(),
                latency_frames: args.latency,
            },
            plan,
            window,
        }
    }

    /// The command's summary: What the driver's records hold, and the audio
    /// function as the health summary gives it for this capture.
    #[derive(Serialize)]
    struct PlayDocument<'a> {
        play: &'a PlayRun,
        audio: &'a FunctionHealth,
    }

    /// `audio play`: Play the run, write the capture, and say what was
    /// played.
    pub(crate) async fn run(
        args: &AudioPlayArgs,
        sink: &CaptureSink,
        bounds: &Bounds,
    ) -> Result<()> {
        let plan = match plan_of(args) {
            Ok(plan) => plan,
            Err(why) => {
                clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
            }
        };
        if !sink.json {
            println!("=== Audio, play ===");
            println!(
                "Playing the marker {} time(s) at {} dBFS into {}, {:.1} seconds in all. This \
                 makes a sound: An 85 ms hiss each time.\n",
                plan.schedule.repeat,
                plan.level_dbfs,
                args.node.as_deref().map_or_else(
                    || "the default sink".to_owned(),
                    |node| format!("node {node}")
                ),
                length_of(&plan.schedule).as_secs_f64()
            );
        }
        let mut player = marker_player(args, plan, Arc::clone(&bounds.window));
        let budget = bounds.working_time();
        let taken = dissector::capture_within("dsido", &mut player, &budget).await;
        let summary = health::interpret(&taken.capture);
        let Some(function) = summary
            .functions
            .iter()
            .find(|function| function.function == Function::Audio)
        else {
            anyhow::bail!("the health summary holds no audio function");
        };
        let run = audio_loop::play_run(&taken.capture.records);
        let document = PlayDocument {
            play: &run,
            audio: function,
        };
        if !sink.emit(&taken.capture.with_summary(&document))? {
            print!("{}", audio_loop::play_text(&run));
            println!();
            print!("{}", health::function_text(function));
            println!(
                "\nPair this capture with a watcher's, with `dsitell audio <this capture> \
                 <dsisee audio stream capture>`."
            );
        }
        if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
            eprintln!("{note}");
        }
        taken.verdict()
    }

    #[cfg(test)]
    mod tests {
        use clap::Parser;

        use super::*;
        use crate::dissect::audio::marker::MarkerPart;
        use crate::dissect::audio::stream_members::{Seen, sample};

        fn args(line: &[&str]) -> AudioPlayArgs {
            AudioPlayArgs::try_parse_from(std::iter::once(&"play").chain(line)).unwrap()
        }

        #[test]
        fn the_defaults_play_one_quiet_marker_with_half_a_second_on_either_side() {
            let plan = plan_of(&args(&[])).unwrap();
            assert!((plan.level_dbfs - -40.0).abs() < f64::EPSILON);
            assert_eq!(
                plan.schedule,
                Schedule {
                    lead_frames: 24_000,
                    interval_frames: 48_000,
                    repeat: 1,
                    tail_frames: 24_000,
                }
            );
            // Half a second, the marker's 4094 frames, and half a second.
            assert_eq!(
                length_of(&plan.schedule),
                Duration::from_nanos(1_085_291_666)
            );
        }

        #[test]
        fn a_level_below_zero_is_taken_as_a_number_and_one_above_is_refused() {
            let quiet = plan_of(&args(&["--level", "-60", "--repeat", "5"])).unwrap();
            assert!((quiet.level_dbfs - -60.0).abs() < f64::EPSILON);
            assert_eq!(quiet.schedule.repeat, 5);
            assert!(
                plan_of(&args(&["--level", "6"]))
                    .unwrap_err()
                    .contains("--level 6")
            );
        }

        #[test]
        fn a_run_that_cannot_be_told_apart_or_is_too_long_is_refused() {
            for (line, said) in [
                (&["--interval-ms", "100"][..], "shorter than two markers"),
                (&["--repeat", "0"], "--repeat 0"),
                (&["--repeat", "5000"], "--repeat 5000"),
                (&["--lead-ms", "70000"], "--lead-ms 70000"),
                (&["--tail-ms", "70000"], "--tail-ms 70000"),
                (&["--latency", "4"], "--latency 4"),
            ] {
                let why = plan_of(&args(line)).unwrap_err();
                assert!(why.contains(said), "{why}");
            }
            // 171 ms is two markers; 200 is taken.
            assert!(plan_of(&args(&["--interval-ms", "200"])).is_ok());
        }

        #[test]
        fn the_driver_declares_that_it_makes_a_sound() {
            let line = args(&["--node", "alsa_output.example", "--latency", "512"]);
            let player = marker_player(&line, plan_of(&line).unwrap(), Arc::default());
            let descriptor = player.descriptor();
            assert_eq!(descriptor.mechanism_id, "play-audio-marker");
            assert_eq!(descriptor.function, "audio");
            assert!(descriptor.gates.side_effects);
            assert!(!descriptor.gates.permission_dialog && !descriptor.gates.needs_privilege);
            assert_eq!(player.aim.node.as_deref(), Some("alsa_output.example"));
            assert_eq!(player.aim.latency_frames, Some(512));
        }

        #[test]
        fn the_markers_begun_are_counted_from_the_buffers_that_begin_one() {
            let part = |index, marker_frame| MarkerPart {
                index,
                first_frame: 0,
                marker_frame,
                offset_in_buffer: 0,
                frames: 1024,
            };
            let buffer = |marker| Seen {
                arrival_ns: 1,
                member: AudioMember::Played(sample::played(0, 1024, 2, marker)),
            };
            let session = Session {
                node_id: None,
                seen: vec![
                    buffer(None),
                    buffer(Some(part(0, 0))),
                    buffer(Some(part(0, 1024))),
                    buffer(Some(part(1, 0))),
                ],
                detections: None,
            };
            assert_eq!(markers_begun(&session), 2);
            assert_eq!(markers_begun(&Session::default()), 0);
        }
    }
}
