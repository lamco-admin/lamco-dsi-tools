//! Audio: The `audio observe` command, and the stream on a sink's monitor.
//!
//! Audio has no protocol of its own to dissect. It is a part of the
//! `PipeWire` graph, which the `pipewire-graph` dissector already records
//! whole, and its timing faults are the xruns the `pipewire-profiler`
//! dissector records. `audio observe`, in this file, runs those two and
//! prints the audio part of what they recorded: The sinks and sources, the
//! streams that play and record, the links between them, the defaults, and
//! the audio part of the health summary. It plays nothing and opens no
//! stream.
//!
//! Timing a sound from playing to hearing takes a stream at each end.
//! `stream` is the command that listens on a sink's monitor, `marker` is the
//! sound that is played and looked for, and `stream_members` is what either
//! stream's events and buffers are as records. The command that plays is
//! `drive::audio_play`, since playing changes the machine, and the client
//! under both is `transport::audio_stream`, which links libpipewire and is
//! built only with the `pipewire` feature. `marker` is in every build, since
//! the driver's arguments name its default level; what of it only the client
//! calls is dead code in a build without one, which the `expect` below
//! states.

#[cfg_attr(
    not(any(test, feature = "pipewire")),
    expect(
        dead_code,
        reason = "the marker's samples and its detector; the client that plays and hears them \
                  links libpipewire and is in a build only with the pipewire feature"
    )
)]
pub(crate) mod marker;
pub(crate) mod stream;
#[cfg(all(feature = "capture", any(test, feature = "pipewire")))]
pub(crate) mod stream_members;

use anyhow::Result;
use serde::Serialize;

use crate::capture::{CaptureSink, Need};
use crate::cli::Bounds;
use crate::dissect::capture::{pipewire_graph, pipewire_profiler};
use crate::dissector::{Dissector, Observation};
use crate::lens::audio::{self, AudioSeen};
use crate::lens::cycle_timing;
use crate::lens::health::{self, Function, FunctionHealth};
use crate::observe;

/// The command's summary: The audio part of the graph, the profiler's xrun
/// count where it gave one, and the audio function as the health summary
/// gives it.
#[derive(Serialize)]
struct AudioObserved<'a> {
    audio_described: &'a AudioSeen,
    /// The profiler's own counter. Absent when the profiler did not run or
    /// reported no driver.
    xrun_count: Option<u64>,
    audio: &'a FunctionHealth,
}

pub(crate) async fn run(tool: &'static str, sink: &CaptureSink, bounds: &Bounds) -> Result<()> {
    let budget = bounds.working_time();
    let mut observation = Observation::begin(tool);
    let graph: Vec<(Need, Box<dyn Dissector>)> = vec![(Need::PwDump, pipewire_graph::dissector())];
    observe::run_each(&mut observation, graph).await;
    // The profiler listens for a short window, which is its own time.
    let mut profiler = pipewire_profiler::dissector(std::sync::Arc::clone(&bounds.window));
    if observation.environment().has(Need::PwProfiler) {
        let _ = observation.run_within(profiler.as_mut(), &budget).await;
    } else {
        let descriptor = profiler.descriptor().clone();
        observation.not_run(
            &descriptor,
            crate::capture::OutcomeStatus::NotAvailable,
            format!(
                "it needs {}, and this session has none",
                Need::PwProfiler.label()
            ),
        );
    }
    let capture = observation.close();

    let summary = health::interpret(&capture);
    let Some(function) = summary
        .functions
        .iter()
        .find(|function| function.function == Function::Audio)
    else {
        anyhow::bail!("the health summary holds no audio function");
    };
    let described = audio::described(&capture.records);
    let xrun_count = cycle_timing::summarize(&capture.records).xrun_count;
    let document = AudioObserved {
        audio_described: &described,
        xrun_count,
        audio: function,
    };
    if !sink.emit(&capture.with_summary(&document))? {
        print_observed(&described, xrun_count, function);
    }
    observe::shortfall(&capture, &budget).map_or(Ok(()), Err)
}

/// What the command prints: The audio part of the graph, the profiler's
/// count of xruns, then the audio function with each route once.
pub(crate) fn print_observed(
    described: &audio::AudioSeen,
    xrun_count: Option<u64>,
    function: &health::FunctionHealth,
) {
    println!("=== Audio ===");
    println!(
        "Read from the PipeWire graph as pw-dump prints it. Nothing was played and no sound \
         was recorded.\n"
    );
    print!("{}", audio::described_text(described));
    match xrun_count {
        Some(count) => println!("Xruns, by the profiler's own counter: {count}"),
        None => println!(
            "Xruns: Not read. The profiler gave no driver cycle, which it does when no graph \
             is running or pw-profiler has no JSON output."
        ),
    }
    println!();
    print!("{}", health::function_text(function));
}
