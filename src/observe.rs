//! The runner behind `observe`: every registered dissector, one capture.
//!
//! It describes the environment, then walks the registry. A dissector is run
//! when the machine has what it needs and none of its gates is closed. One
//! that is not run is listed with the reason, so the report says what was not
//! looked at as plainly as what was. The runner drives every dissector through
//! the one [`Dissector`] trait and knows no protocol.

use std::sync::Arc;

use crate::capture::{Capture, CutShortBy, DissectorOutcome, Environment, Need, OutcomeStatus};
use crate::cli::{Interrupted, ReportedShortfall, WorkingTime};
use crate::dissector::{Descriptor, Dissector, Observation};
use crate::environment;
use crate::fault::Fault;

/// What the user chose for this run.
pub(crate) struct Options {
    /// Run the dissectors that show a permission dialog.
    pub allow_dialogs: bool,
    /// Which services started on demand this run may start when they are not
    /// running: The portal, and with `--wake-services` a desktop's display
    /// configuration service too.
    pub wake: crate::dissect::protocols::portal::WakeArgs,
    /// How long to wait for a person, for the dissectors that show a dialog.
    #[cfg(any(feature = "eis", feature = "capture"))]
    pub dialog: crate::transport::portal_session::DialogWait,
    /// Where a dissector that records for a window counts that time, and
    /// where it is told to end early.
    pub window: Arc<crate::cli::RequestedWindow>,
}

/// A dissector the registry may select: its constructor, and what the machine
/// has to have for it to be worth running. The dissector's own [`Descriptor`]
/// supplies its identity and its gates, so the registry never restates them.
struct Candidate {
    needs: Need,
    make: fn(&Options) -> Box<dyn Dissector>,
}

/// Every dissector `observe` knows, in the order they are run: what the
/// session is first, then what it offers, then what it is doing.
///
/// The stream on a sink's monitor (`dsisee audio stream`) is left out, though
/// it shows no dialog and plays nothing. It says something only over a window
/// of seconds, and `PipeWire` runs a sink while a stream is linked to its
/// monitor, so the graph this same run records would show a sink running
/// because the instrument was listening to it.
fn registry() -> Vec<Candidate> {
    use crate::dissect::{capture, input, protocols, session};

    let candidates = [
        Candidate {
            needs: Need::Nothing,
            make: |_| session::compositor::dissector(),
        },
        Candidate {
            needs: Need::Nothing,
            make: |_| input::libei_install::dissector(),
        },
        Candidate {
            needs: Need::Nothing,
            make: |_| input::kernel_input::dissector(),
        },
        Candidate {
            needs: Need::SystemBus,
            make: |_| session::logind::dissector(),
        },
        Candidate {
            needs: Need::WaylandSocket,
            make: |_| protocols::wayland_registry::dissector(),
        },
        Candidate {
            needs: Need::SessionBus,
            make: |options| {
                protocols::portal::dissector(std::time::Duration::ZERO, options.wake.portal())
            },
        },
        Candidate {
            needs: Need::SessionBus,
            make: |_| session::remote_desktop_interface::dissector(),
        },
        Candidate {
            needs: Need::PwDump,
            make: |_| capture::pipewire_graph::dissector(),
        },
        Candidate {
            needs: Need::PwProfiler,
            make: |options| capture::pipewire_profiler::dissector(Arc::clone(&options.window)),
        },
        #[cfg(feature = "capture")]
        Candidate {
            needs: Need::WaylandSocket,
            make: |options| capture::ext_image_copy::dissector(Arc::clone(&options.window)),
        },
        #[cfg(feature = "capture")]
        Candidate {
            needs: Need::WaylandSocket,
            make: |options| capture::wlr_screencopy::dissector(Arc::clone(&options.window)),
        },
    ];
    let mut all: Vec<Candidate> = candidates.into();
    all.extend(later_candidates());
    all
}

/// The dissectors that came with the clipboard and the outputs, and after
/// them the ones that show a permission dialog, which are run last.
fn later_candidates() -> Vec<Candidate> {
    use crate::dissect::output;

    let candidates = [
        // The clipboard and the outputs are read as they are: No content,
        // and no change.
        #[cfg(feature = "clipboard")]
        Candidate {
            needs: Need::WaylandSocket,
            make: |_| crate::dissect::clipboard::route::ext_dissector(),
        },
        #[cfg(feature = "clipboard")]
        Candidate {
            needs: Need::WaylandSocket,
            make: |_| crate::dissect::clipboard::route::wlr_dissector(),
        },
        #[cfg(feature = "outputs")]
        Candidate {
            needs: Need::WaylandSocket,
            make: |options| {
                output::wayland_outputs::dissector(
                    std::time::Duration::ZERO,
                    Arc::clone(&options.window),
                )
            },
        },
        #[cfg(feature = "outputs")]
        Candidate {
            needs: Need::WaylandSocket,
            make: |options| {
                output::wlr_output_management::dissector(
                    std::time::Duration::ZERO,
                    Arc::clone(&options.window),
                )
            },
        },
        #[cfg(feature = "outputs")]
        Candidate {
            needs: Need::WaylandSocket,
            make: |options| {
                output::kde_output_device::dissector(
                    std::time::Duration::ZERO,
                    Arc::clone(&options.window),
                )
            },
        },
        Candidate {
            needs: Need::SessionBus,
            make: |options| {
                output::display_config::dissector(
                    &output::display_config::MUTTER,
                    options.wake.services(),
                )
            },
        },
        Candidate {
            needs: Need::SessionBus,
            make: |options| {
                output::display_config::dissector(
                    &output::display_config::KSCREEN,
                    options.wake.services(),
                )
            },
        },
        #[cfg(feature = "capture")]
        Candidate {
            needs: Need::SessionBus,
            make: |options| {
                crate::dissect::capture::portal_screencast::dissector(
                    options.dialog.clone(),
                    Arc::clone(&options.window),
                )
            },
        },
        #[cfg(feature = "eis")]
        Candidate {
            needs: Need::SessionBus,
            make: |options| {
                crate::dissect::input::eis::dissector(
                    options.dialog.clone(),
                    Arc::clone(&options.window),
                )
            },
        },
        #[cfg(all(feature = "clipboard", feature = "eis"))]
        Candidate {
            needs: Need::SessionBus,
            make: |options| {
                crate::dissect::clipboard::route::portal_dissector(
                    options.dialog.clone(),
                    Arc::clone(&options.window),
                )
            },
        },
    ];
    candidates.into()
}

/// Run the dissectors a command lists, each when the session has what it
/// needs, into one capture. One that cannot run here is listed with the
/// reason. This is what a command does that reads what several dissectors
/// record and has no window: `input routes`, `clipboard routes` and `output
/// observe`.
pub(crate) async fn observe_each(
    tool: &'static str,
    candidates: Vec<(Need, Box<dyn Dissector>)>,
) -> Capture {
    let mut observation = Observation::begin(tool);
    run_each(&mut observation, candidates).await;
    observation.close()
}

/// The same, into a capture that is already being taken.
pub(crate) async fn run_each(
    observation: &mut Observation,
    candidates: Vec<(Need, Box<dyn Dissector>)>,
) {
    for (need, mut dissector) in candidates {
        if observation.environment().has(need) {
            // A dissector that falls short is in the capture with its
            // outcome, which is what the command's summary reads.
            let _ = observation.run(dissector.as_mut()).await;
        } else {
            let descriptor = dissector.descriptor().clone();
            observation.not_run(
                &descriptor,
                OutcomeStatus::NotAvailable,
                format!("it needs {}, and this session has none", need.label()),
            );
        }
    }
}

/// Why a candidate is not run, or nothing when it may be.
fn reason_not_to_run(
    desc: &Descriptor,
    needs: Need,
    env: &Environment,
    allow_dialogs: bool,
) -> Option<(OutcomeStatus, String)> {
    if let Some(reason) = desc.gates.reason_to_skip(allow_dialogs) {
        return Some((OutcomeStatus::Skipped, reason.to_owned()));
    }
    if !env.has(needs) {
        return Some((
            OutcomeStatus::NotAvailable,
            format!("it needs {}, and this session has none", needs.label()),
        ));
    }
    None
}

/// Run every dissector that may run into one capture. A dissector that falls
/// short is listed with how, and the others still run.
///
/// The command's working time is the one limit on all of them. When it runs
/// out, what finished is kept: The dissector that was running and those whose
/// turn had not come are listed as timed out, marked as cut short by the
/// command's limit, and the capture is closed as it stands.
pub(crate) async fn observe(
    tool: &'static str,
    options: &Options,
    budget: &WorkingTime<'_>,
) -> Capture {
    observe_candidates(tool, registry(), options, budget).await
}

async fn observe_candidates(
    tool: &'static str,
    candidates: Vec<Candidate>,
    options: &Options,
    budget: &WorkingTime<'_>,
) -> Capture {
    let mut observation = Observation::begin(tool);

    for candidate in candidates {
        let mut dissector = (candidate.make)(options);
        let desc = dissector.descriptor().clone();

        if let Some((status, detail)) = reason_not_to_run(
            &desc,
            candidate.needs,
            observation.environment(),
            options.allow_dialogs,
        ) {
            observation.not_run(&desc, status, detail);
            continue;
        }
        if let Some(by) = budget.ended_by() {
            observation.not_reached(&desc, by, budget);
            continue;
        }
        // The fault is already in the dissector's outcome, which is where a
        // reader of the capture finds it.
        let _ = observation.run_within(dissector.as_mut(), budget).await;
    }

    observation.close()
}

/// The dissectors a capture lists as cut short, as the error the command
/// ends with: A time limit that ran out, or a signal. Nothing when every one
/// finished.
pub(crate) fn shortfall(capture: &Capture, budget: &WorkingTime<'_>) -> Option<anyhow::Error> {
    let by = capture.dissectors.iter().find_map(|d| d.cut_short_by)?;
    let unfinished: Vec<&str> = capture
        .dissectors
        .iter()
        .filter(|d| d.cut_short_by.is_some())
        .map(|d| d.mechanism_id.as_str())
        .collect();
    if by == CutShortBy::CommandTimeLimit {
        return Some(
            ReportedShortfall(Fault::timed_out(format!(
                "the working time limit of {} seconds (--timeout) ran out. The capture holds \
                 what finished; listed in it as cut short: {}",
                budget.limit_secs(),
                unfinished.join(", ")
            )))
            .into(),
        );
    }
    Some(
        Interrupted {
            by,
            message: format!(
                "ended by {}. The capture holds what finished; listed in it as cut short: {}",
                by.label(),
                unfinished.join(", ")
            ),
        }
        .into(),
    )
}

/// What `observe` prints as text: the capture's header and each dissector's
/// outcome. The records are in the JSON form.
/// What `check` prints: The summary of the capture, then its health.
pub(crate) fn print_checked(capture: &Capture, summary: &crate::lens::health::HealthSummary) {
    print_summary(capture);
    println!("\n=== Health of this capture ===");
    print!("{}", crate::lens::health::to_text(summary));
}

pub(crate) fn print_summary(capture: &Capture) {
    println!(
        "=== {} observe (schema {}) ===",
        capture.tool, capture.schema_version
    );
    println!(
        "host: {}  tool: {} {}",
        capture.host.as_deref().unwrap_or("not recorded"),
        capture.tool,
        capture.tool_version
    );
    if let Some(env) = &capture.environment {
        environment::print_summary(env);
    }
    println!(
        "clock: machine={} boot={}",
        capture.clock.machine_id.as_deref().unwrap_or("absent"),
        capture.clock.boot_id.as_deref().unwrap_or("absent")
    );

    println!("\ndissectors:");
    for d in capture
        .dissectors
        .iter()
        .filter(|d| d.status != OutcomeStatus::Skipped)
    {
        println!(
            "  {:<22} {:<14} {} records",
            d.mechanism_id,
            d.status.label(),
            d.record_count
        );
        if let Some(detail) = &d.detail {
            println!("      {detail}");
        }
    }

    let skipped: Vec<&DissectorOutcome> = capture
        .dissectors
        .iter()
        .filter(|d| d.status == OutcomeStatus::Skipped)
        .collect();
    if !skipped.is_empty() {
        println!("\nskipped:");
        for d in skipped {
            println!(
                "  {:<22} {}",
                d.mechanism_id,
                d.detail.as_deref().unwrap_or("")
            );
        }
    }
    println!("\ntotal records: {}", capture.records.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Gates;

    fn descriptor(gates: Gates) -> Descriptor {
        Descriptor {
            mechanism_id: "test",
            function: "input",
            transport: "libei",
            observability: "first-party",
            finding_prefix: "input.test",
            gates,
        }
    }

    fn environment_with(present: &[Need]) -> Environment {
        Environment {
            wayland_display: None,
            xdg_runtime_dir: None,
            present: present.to_vec(),
        }
    }

    #[test]
    fn every_dissector_has_its_own_identity() {
        let options = test_options();
        let mut ids: Vec<&'static str> = registry()
            .iter()
            .map(|c| (c.make)(&options).descriptor().mechanism_id)
            .collect();
        for expected in [
            "compositor-identity",
            "libei-install",
            "logind",
            "wayland-registry",
            "portal",
            "remote-desktop-interface",
            "pipewire-graph",
            "pipewire-profiler",
        ] {
            assert!(ids.contains(&expected), "{expected} is not registered");
        }
        // Every capture route has a dissector, in a build with the feature.
        for capture in ["ext-image-copy", "wlr-screencopy", "portal-screencast"] {
            assert_eq!(
                ids.contains(&capture),
                cfg!(feature = "capture"),
                "{capture}"
            );
        }
        for output in ["mutter-display-config", "kscreen"] {
            assert!(ids.contains(&output), "{output} is not registered");
        }
        for clipboard in ["ext-data-control", "wlr-data-control"] {
            assert_eq!(
                ids.contains(&clipboard),
                cfg!(feature = "clipboard"),
                "{clipboard}"
            );
        }
        for output in [
            "wayland-outputs",
            "wlr-output-management",
            "kde-output-device",
        ] {
            assert_eq!(ids.contains(&output), cfg!(feature = "outputs"), "{output}");
        }
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count);
    }

    #[test]
    fn every_dissector_is_known_to_the_lens_that_reads_a_capture_again() {
        // `dsitell replay` names the mechanisms no lens of its build reads.
        // A dissector added here and not there would be reported as one.
        let options = test_options();
        for candidate in registry() {
            let id = (candidate.make)(&options).descriptor().mechanism_id;
            assert!(
                crate::lens::replay::KNOWN_MECHANISMS.contains(&id),
                "`{id}` is registered and is not in lens::replay::KNOWN_MECHANISMS"
            );
        }
    }

    #[test]
    fn a_dialog_dissector_is_skipped_unless_dialogs_are_allowed() {
        let env = environment_with(&[Need::WaylandSocket, Need::SessionBus, Need::SystemBus]);
        let dialog = descriptor(Gates {
            permission_dialog: true,
            ..Gates::NONE
        });

        let (status, detail) = reason_not_to_run(&dialog, Need::SessionBus, &env, false).unwrap();
        assert_eq!(status, OutcomeStatus::Skipped);
        assert!(detail.contains("permission dialog"));

        assert!(reason_not_to_run(&dialog, Need::SessionBus, &env, true).is_none());
    }

    #[test]
    fn a_missing_transport_is_not_available_and_says_what_was_needed() {
        let env = environment_with(&[Need::SessionBus, Need::SystemBus]);
        let (status, detail) =
            reason_not_to_run(&descriptor(Gates::NONE), Need::WaylandSocket, &env, false).unwrap();
        assert_eq!(status, OutcomeStatus::NotAvailable);
        assert!(detail.contains("Wayland"));
    }

    #[test]
    fn a_closed_gate_is_reported_before_a_missing_transport() {
        // The gate is the user's to open; saying "not available" first would
        // hide that the dissector was never going to be run.
        let env = environment_with(&[]);
        let dialog = descriptor(Gates {
            permission_dialog: true,
            ..Gates::NONE
        });
        let (status, _) = reason_not_to_run(&dialog, Need::SessionBus, &env, false).unwrap();
        assert_eq!(status, OutcomeStatus::Skipped);
    }

    #[test]
    fn the_dialog_dissectors_are_registered_and_gated() {
        // The registry's own promise: nothing in it runs a dialog by default.
        let options = test_options();
        let gated: Vec<&'static str> = registry()
            .iter()
            .map(|c| (c.make)(&options).descriptor().clone())
            .filter(|d| d.gates != Gates::NONE)
            .map(|d| d.mechanism_id)
            .collect();
        let mut expected = Vec::new();
        if cfg!(feature = "capture") {
            expected.push("portal-screencast");
        }
        if cfg!(feature = "eis") {
            expected.push("eis");
        }
        if cfg!(all(feature = "clipboard", feature = "eis")) {
            expected.push("portal-clipboard");
        }
        assert_eq!(gated, expected);
        // And each is gated by its dialog alone: It changes nothing.
        let env = environment_with(&[Need::SessionBus]);
        for candidate in registry() {
            let dissector = (candidate.make)(&options);
            let desc = dissector.descriptor();
            if desc.gates == Gates::NONE {
                continue;
            }
            let (status, detail) = reason_not_to_run(desc, candidate.needs, &env, false).unwrap();
            assert_eq!(status, OutcomeStatus::Skipped, "{}", desc.mechanism_id);
            assert!(detail.contains("--allow-dialogs"));
            assert!(reason_not_to_run(desc, candidate.needs, &env, true).is_none());
        }
    }

    /// A dissector that answers after a set time, or never.
    struct Slow {
        descriptor: Descriptor,
        answers_after: Option<std::time::Duration>,
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for Slow {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(
            &mut self,
        ) -> Result<Vec<crate::record::Record>, crate::dissector::FellShort> {
            match self.answers_after {
                Some(delay) => tokio::time::sleep(delay).await,
                None => std::future::pending().await,
            }
            Ok(vec![crate::record::Record::observed_now(
                (self.descriptor.mechanism_id, "test.slow"),
                "fact",
                crate::record::Kind::Snapshot,
                crate::record::Native::Null,
            )])
        }
    }

    fn slow(mechanism_id: &'static str, answers_after_ms: Option<u64>) -> Box<dyn Dissector> {
        Box::new(Slow {
            descriptor: Descriptor {
                mechanism_id,
                ..descriptor(Gates::NONE)
            },
            answers_after: answers_after_ms.map(std::time::Duration::from_millis),
        })
    }

    #[tokio::test]
    async fn a_time_limit_keeps_what_finished_and_marks_the_rest_timed_out() {
        let candidates = vec![
            Candidate {
                needs: Need::Nothing,
                make: |_| slow("quick", Some(5)),
            },
            Candidate {
                needs: Need::Nothing,
                make: |_| slow("hangs", None),
            },
            Candidate {
                needs: Need::Nothing,
                make: |_| slow("never-reached", Some(5)),
            },
            // A dissector that needs what the session lacks is still reported
            // as that: saying so takes no time.
            Candidate {
                needs: Need::WaylandSocket,
                make: |_| slow("no-display", Some(5)),
            },
        ];
        let person = crate::timing::HumanWait::default();
        let window = crate::cli::RequestedWindow::default();
        let budget = WorkingTime::begin(1, &person, &window);
        let mut options = test_options();
        options.allow_dialogs = true;

        // The test runs with no Wayland socket requirement met by design.
        let capture = observe_candidates("dsisee", candidates, &options, &budget).await;

        let outcome = |id: &str| capture.dissector(id).unwrap();
        assert_eq!(outcome("quick").status, OutcomeStatus::Ran);
        assert_eq!(outcome("quick").cut_short_by, None);
        // What finished is in the capture.
        assert_eq!(capture.records.len(), 1);
        assert_eq!(capture.records[0].mechanism_id, "quick");

        let hung = outcome("hangs");
        assert_eq!(hung.status, OutcomeStatus::TimedOut);
        assert_eq!(hung.cut_short_by, Some(CutShortBy::CommandTimeLimit));
        assert!(hung.took.is_some(), "it had been started");
        assert!(hung.detail.as_deref().unwrap().contains("cut off while"));
        assert!(hung.detail.as_deref().unwrap().contains("--timeout"));

        let unreached = outcome("never-reached");
        assert_eq!(unreached.status, OutcomeStatus::TimedOut);
        assert_eq!(unreached.cut_short_by, Some(CutShortBy::CommandTimeLimit));
        assert!(unreached.took.is_none(), "it was never started");
        assert!(unreached.detail.as_deref().unwrap().contains("not started"));

        if !capture
            .environment
            .as_ref()
            .unwrap()
            .has(Need::WaylandSocket)
        {
            assert_eq!(outcome("no-display").status, OutcomeStatus::NotAvailable);
        }

        let error = shortfall(&capture, &budget).unwrap();
        let fault = &error.downcast_ref::<ReportedShortfall>().unwrap().0;
        assert_eq!(fault.kind, crate::fault::FaultKind::TimedOut);
        assert!(
            fault.message.contains("hangs, never-reached"),
            "{}",
            fault.message
        );
        assert!(fault.message.contains("1 seconds"));

        let json = serde_json::to_value(&capture).unwrap();
        assert_eq!(json["dissectors"][1]["status"], "timed_out");
        assert_eq!(json["dissectors"][1]["cut_short_by"], "command_time_limit");
        // A dissector that finished carries no such member at all.
        assert!(json["dissectors"][0].get("cut_short_by").is_none());
    }

    #[tokio::test]
    async fn a_run_inside_its_limit_has_no_shortfall() {
        let candidates = vec![Candidate {
            needs: Need::Nothing,
            make: |_| slow("quick", Some(1)),
        }];
        let person = crate::timing::HumanWait::default();
        let window = crate::cli::RequestedWindow::default();
        let budget = WorkingTime::begin(0, &person, &window);
        let capture = observe_candidates("dsisee", candidates, &test_options(), &budget).await;
        assert_eq!(capture.dissectors[0].status, OutcomeStatus::Ran);
        assert!(shortfall(&capture, &budget).is_none());
    }

    fn test_options() -> Options {
        Options {
            allow_dialogs: false,
            wake: crate::dissect::protocols::portal::WakeArgs::default(),
            #[cfg(any(feature = "eis", feature = "capture"))]
            dialog: crate::transport::portal_session::DialogWait {
                limit: None,
                person: std::sync::Arc::default(),
                tell_person: false,
            },
            window: Arc::default(),
        }
    }
}
