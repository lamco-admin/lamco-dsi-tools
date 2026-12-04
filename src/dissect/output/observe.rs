//! `output observe`: What this desktop's outputs are, through every
//! interface that describes them.
//!
//! The command runs the output dissectors that can run here and prints each
//! output as each interface describes it, then the outputs part of the health
//! summary of that capture. `wl_output` with `xdg-output` and
//! `wlr-output-management` are Wayland protocols and are read in a build with
//! the outputs feature; Mutter's and `KScreen`'s display configuration are
//! D-Bus calls and are read in every build. Nothing is changed: The one thing
//! that changes an output is `dsido output set`. A display configuration
//! service that is not running is started only with `--wake-services`.

use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use super::display_config;
use crate::capture::{CaptureSink, Need};
use crate::cli::Bounds;
use crate::dissect::protocols::wayland_registry;
use crate::dissector::{Dissector, Observation};
use crate::lens::health::{self, Function, FunctionHealth};
use crate::lens::outputs::{self, OutputSeen};
use crate::observe;
use crate::transport::Fault;

/// Arguments for `output observe`.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct OutputObserveArgs {
    /// How long to go on recording `wl_output` and `xdg_output` events, in seconds (0 records the present state)
    #[arg(short, long, default_value = "0")]
    pub duration: u64,

    /// If a desktop's display configuration service is started on demand and is not running, ask D-Bus to start it, and record that the instrument did
    #[arg(long)]
    pub wake_services: bool,

    /// Describe only the output of this name, as each interface names it; every output is still recorded
    #[arg(short, long, value_name = "NAME")]
    pub output: Option<String>,
}

/// The command's summary: The outputs as each interface describes them, and
/// the outputs function as the health summary gives it.
#[derive(Serialize)]
struct OutputsObserved<'a> {
    outputs_described: &'a [OutputSeen],
    outputs: &'a FunctionHealth,
}

pub(crate) async fn run(
    tool: &'static str,
    args: &OutputObserveArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let watch = Duration::from_secs(args.duration);
    let budget = bounds.working_time();
    let mut observation = Observation::begin(tool);
    #[cfg_attr(
        not(feature = "outputs"),
        expect(
            unused_mut,
            reason = "the Wayland dissectors are added in a build with the outputs feature"
        )
    )]
    let mut snapshots: Vec<(Need, Box<dyn Dissector>)> = vec![
        (Need::WaylandSocket, wayland_registry::dissector()),
        (
            Need::SessionBus,
            display_config::dissector(&display_config::MUTTER, args.wake_services),
        ),
        (
            Need::SessionBus,
            display_config::dissector(&display_config::KSCREEN, args.wake_services),
        ),
    ];
    #[cfg(feature = "outputs")]
    snapshots.push((
        Need::WaylandSocket,
        super::wlr_output_management::dissector(Duration::ZERO, std::sync::Arc::default()),
    ));
    #[cfg(feature = "outputs")]
    snapshots.push((
        Need::WaylandSocket,
        super::kde_output_device::dissector(Duration::ZERO, std::sync::Arc::default()),
    ));
    observe::run_each(&mut observation, snapshots).await;
    // The one that watches comes last and has the window, so that what an
    // independent client is told while an output changes is in the capture.
    #[cfg(feature = "outputs")]
    {
        let mut watcher =
            super::wayland_outputs::dissector(watch, std::sync::Arc::clone(&bounds.window));
        if observation.environment().has(Need::WaylandSocket) {
            let _ = observation.run_within(watcher.as_mut(), &budget).await;
        } else {
            let descriptor = watcher.descriptor().clone();
            observation.not_run(
                &descriptor,
                crate::capture::OutcomeStatus::NotAvailable,
                format!(
                    "it needs {}, and this session has none",
                    Need::WaylandSocket.label()
                ),
            );
        }
    }
    #[cfg(not(feature = "outputs"))]
    let _ = watch;
    let capture = observation.close();

    let summary = health::interpret(&capture);
    let Some(function) = summary
        .functions
        .iter()
        .find(|function| function.function == Function::Outputs)
    else {
        anyhow::bail!("the health summary holds no outputs function");
    };
    let described = only_named(outputs::described(&capture.records), args.output.as_deref())?;
    let document = OutputsObserved {
        outputs_described: &described,
        outputs: function,
    };
    if !sink.emit(&capture.with_summary(&document))? {
        print_observed(&described, function);
    }
    observe::shortfall(&capture, &budget).map_or(Ok(()), Err)
}

/// The descriptions of the output of one name, or all of them when none is
/// named. The capture holds every output either way: The name chooses what
/// the command describes, and a name no interface gave is an answer of its
/// own, with the names that were given.
fn only_named(described: Vec<OutputSeen>, wanted: Option<&str>) -> Result<Vec<OutputSeen>, Fault> {
    let Some(wanted) = wanted else {
        return Ok(described);
    };
    let mut names: Vec<&str> = described
        .iter()
        .filter_map(|output| output.name.as_deref())
        .collect();
    names.sort_unstable();
    names.dedup();
    if !names.contains(&wanted) {
        return Err(Fault::not_available(format!(
            "no interface describes an output named `{wanted}`. Outputs named: {}",
            if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(", ")
            }
        )));
    }
    Ok(described
        .into_iter()
        .filter(|output| output.name.as_deref() == Some(wanted))
        .collect())
}

/// What the command prints: The outputs under the dissector that described
/// them, then the outputs function with each route once.
pub(crate) fn print_observed(described: &[OutputSeen], function: &FunctionHealth) {
    println!("=== Outputs ===");
    println!("Each output as each interface describes it. Nothing was changed.\n");
    print!("{}", outputs::described_text(described));
    println!();
    print!("{}", health::function_text(function));
    if !cfg!(feature = "outputs") {
        println!(
            "\nThis build has no outputs feature, so wl_output, xdg-output, \
             wlr-output-management and kde_output_device_v2 were not read."
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(source: &str, name: Option<&str>) -> OutputSeen {
        OutputSeen {
            source: source.to_owned(),
            id: 1,
            name: name.map(str::to_owned),
            enabled: Some(true),
            width: Some(1920),
            height: Some(1080),
            refresh_mhz: Some(60_000),
            scale: Some(1.0),
            logical_width: None,
            logical_height: None,
            modes: 1,
            records: Vec::new(),
        }
    }

    #[test]
    fn one_output_is_described_by_its_name_through_every_interface_that_names_it() {
        let all = || {
            vec![
                seen("wayland-outputs", Some("DP-1")),
                seen("wayland-outputs", Some("HDMI-A-1")),
                seen("wlr-output-management", Some("HDMI-A-1")),
                seen("kscreen", None),
            ]
        };
        assert_eq!(only_named(all(), None).unwrap().len(), 4);
        let one = only_named(all(), Some("HDMI-A-1")).unwrap();
        let sources: Vec<&str> = one.iter().map(|output| output.source.as_str()).collect();
        assert_eq!(sources, ["wayland-outputs", "wlr-output-management"]);

        let none = only_named(all(), Some("eDP-1")).unwrap_err();
        assert_eq!(none.kind, crate::transport::FaultKind::NotAvailable);
        assert!(none.message.contains("`eDP-1`"), "{none}");
        assert!(none.message.contains("DP-1, HDMI-A-1"), "{none}");
    }
}
