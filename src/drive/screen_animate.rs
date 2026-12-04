//! `dsido screen animate`: A window that changes the screen at a requested
//! rate, each frame with a screen marker.
//!
//! A capture route delivers a frame when the screen changes: A screen cast's
//! stream has a variable frame rate by its own format, and a copy with damage
//! waits for damage. So a capture probe of an idle screen gets a handful of
//! frames and no distribution. This is the change such a probe needs, made by
//! the tool
//! and recorded by it: A window that commits a frame for each tick of a
//! schedule, with the tick's deadline, the commit, the frame callback and the
//! presentation feedback, and the ticks it missed itself.
//!
//! It is `dsido`'s because changing what the screen shows is its whole
//! purpose. The window is the witness's (`dissect::input::witness`), which
//! this drives on a schedule in place of answering input with it.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;

use crate::capture::CaptureSink;
use crate::cli::Bounds;
use crate::dissect::input::witness::{self, AnimationPlan, HIGHEST_RATE, Pattern};
use crate::dissector;
use crate::drive::session_inhibit::WhileInhibited;
use crate::lens::glass;
use crate::lens::session_state::SessionSeen;
use crate::soak::SoakArgs;

/// Arguments for `screen animate`.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct ScreenAnimateArgs {
    /// How long the window stays open and presents, in seconds
    #[arg(short, long, default_value_t = 10)]
    pub duration: u64,

    /// Frames to present in a second, 1 to 240
    #[arg(long, value_name = "HZ", default_value_t = 60)]
    pub rate: u32,

    /// What changes from one frame to the next beside the marker
    #[arg(long, value_enum, default_value_t)]
    pub pattern: Pattern,

    /// Ask the compositor to make the window fill an output
    #[arg(long)]
    pub fullscreen: bool,

    /// Make the window fill this output, by the name `wl_output` gives it
    #[arg(short, long, value_name = "NAME")]
    pub output: Option<String>,

    #[command(flatten)]
    pub soak: SoakArgs,

    /// Hold the idle inhibitors of logind and the session while the window presents, so a long run is not locked away
    #[arg(long)]
    pub inhibit_idle: bool,
}

/// The plan a command line names. A rate nothing can present at is a usage
/// error.
fn plan_of(args: &ScreenAnimateArgs) -> Result<AnimationPlan, String> {
    if args.rate == 0 || args.rate > HIGHEST_RATE {
        return Err(format!(
            "--rate {} is not a rate this presents at: It has to be from 1 to {HIGHEST_RATE}",
            args.rate
        ));
    }
    Ok(AnimationPlan {
        // A long run's length is --soak's.
        duration: args.soak.soak.unwrap_or(Duration::from_secs(args.duration)),
        output: args.output.clone(),
        rate: args.rate,
        pattern: args.pattern,
        fullscreen: args.fullscreen,
    })
}

/// `screen animate`: Open the window, present on the schedule, write the
/// capture, and say what was presented and what was missed. The time the
/// window is open is the window that was asked for, and is not counted
/// against `--timeout`.
pub(crate) async fn run(
    args: &ScreenAnimateArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let plan = match plan_of(args) {
        Ok(plan) => plan,
        Err(why) => {
            clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
        }
    };
    let stream = args.soak.plan(sink, "screen animate")?;
    if !sink.json {
        println!("=== Screen animation, with a marker in each frame ===");
    }
    let mut animator = witness::animator(plan, !sink.json, Arc::clone(&bounds.window));
    // With --inhibit-idle the inhibitors are taken before the window opens
    // and given back when it has closed, around the animation and in its
    // capture.
    let mut inhibited;
    let driver: &mut dyn dissector::Dissector = if args.inhibit_idle {
        inhibited = WhileInhibited {
            inner: animator.as_mut(),
            command: "screen animate",
            window: Arc::clone(&bounds.window),
        };
        &mut inhibited
    } else {
        animator.as_mut()
    };
    let budget = bounds.working_time();
    if let Some(stream) = &stream {
        return dissector::stream_within("dsido", driver, &budget, stream)
            .await?
            .finish(sink.json);
    }
    let taken = dissector::capture_within("dsido", driver, &budget).await;
    let seen = glass::animated(&taken.capture.records);
    if !sink.emit(&taken.capture.with_summary(&seen))? {
        print!("{}", glass::animated_text(&seen));
        // What the session did while the window presented, and the
        // inhibitors that were held.
        print!(
            "{}",
            SessionSeen::of(&taken.capture.records, taken.capture.window.start.value_ns).to_text()
        );
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(rate: u32) -> ScreenAnimateArgs {
        ScreenAnimateArgs {
            duration: 4,
            rate,
            pattern: Pattern::Flash,
            fullscreen: true,
            output: None,
            soak: SoakArgs {
                soak: None,
                soak_cap: 0,
                soak_progress: Duration::ZERO,
            },
            inhibit_idle: false,
        }
    }

    #[test]
    fn the_plan_holds_what_the_line_named() {
        let plan = plan_of(&args(30)).unwrap();
        assert_eq!(plan.duration, Duration::from_secs(4));
        assert_eq!(
            (plan.rate, plan.pattern, plan.fullscreen),
            (30, Pattern::Flash, true)
        );
    }

    #[test]
    fn a_long_run_presents_for_the_time_soak_names() {
        let mut long = args(60);
        long.soak.soak = Some(Duration::from_secs(7200));
        assert_eq!(plan_of(&long).unwrap().duration, Duration::from_secs(7200));
    }

    #[test]
    fn a_rate_nothing_presents_at_is_refused_before_anything_is_opened() {
        assert!(plan_of(&args(0)).unwrap_err().contains("from 1 to 240"));
        assert!(plan_of(&args(241)).is_err());
        assert!(plan_of(&args(1)).is_ok());
        assert!(plan_of(&args(240)).is_ok());
    }

    #[test]
    fn the_animation_declares_that_it_changes_the_machine() {
        let driver = witness::animator(plan_of(&args(60)).unwrap(), false, Arc::default());
        let descriptor = driver.descriptor();
        assert_eq!(descriptor.mechanism_id, glass::ANIMATION);
        assert!(descriptor.gates.side_effects);
        assert!(!descriptor.gates.permission_dialog && !descriptor.gates.needs_privilege);
        assert_eq!(descriptor.function, "capture");
    }
}
