//! `dsido output set`: Change an output's mode, scale or transform, and put
//! it back.
//!
//! No two desktops change an output the same way, so the command has three
//! routes and one contract. On a wlroots compositor it goes through
//! `wlr-output-management`, on GNOME through Mutter's `DisplayConfig` on the
//! session bus, and on `KWin` through `kde_output_management_v2`. On each it
//! reads the output's state, asks the desktop to test the change where the
//! interface has a test, and applies it only when the test succeeded. It
//! holds the change for a while, recording every event it causes, and then
//! applies the state it read first, whatever happened in between: When the
//! apply failed, when the hold was cut short by the time limit or a signal,
//! and when the connection reported an error it could still write past. The
//! capture holds each request with when it was asked and each answer and
//! event with when it arrived.
//!
//! The route is the one the session has, and the command says which it took
//! and why. Nothing is tried and silently replaced: With no route the
//! command says so and names all three.
//!
//! With `--test-only` nothing is applied and the machine is not changed.
//! `KWin`'s protocol has no test, so there the flag ends the command as not
//! available.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;

use crate::capture::CaptureSink;
use crate::cli::Bounds;
use crate::dissect::output::mutter_monitors_config::{self, MutterPlan};
use crate::dissect::output::wlr_output_management::{self, SetPlan};
use crate::dissect::output::{display_config, kde_output_management};
use crate::dissector::{self, Dissector};
use crate::lens::outputs as summary;
use crate::transport::dbus::{self, Bus};
use crate::transport::wayland::{self, Global};
use crate::transport::{Fault, FaultKind};

/// Which interface the change goes through.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RouteChoice {
    /// The interface this session has: wlr-output-management, `KWin`'s output management, or Mutter's `DisplayConfig`
    #[default]
    Auto,
    /// wlr-output-management, of wlroots compositors
    Wlr,
    /// `org.gnome.Mutter.DisplayConfig` on the session bus, of GNOME
    Mutter,
    /// `kde_output_management_v2`, of `KWin`
    Kde,
}

/// Arguments for `output set`.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct OutputSetArgs {
    /// The output to change, by the name its head, monitor or device has (default: the first enabled output)
    #[arg(short, long, value_name = "NAME")]
    pub output: Option<String>,

    /// The mode to set, as `WIDTHxHEIGHT` or `WIDTHxHEIGHT@HZ`; it has to be one the output offers
    #[arg(long, value_name = "MODE")]
    pub mode: Option<String>,

    /// The scale to set
    #[arg(long, value_name = "FACTOR")]
    pub scale: Option<f64>,

    /// The transform to set: normal, 90, 180, 270, flipped, `flipped_90`, `flipped_180` or `flipped_270`
    #[arg(long, value_name = "TRANSFORM")]
    pub transform: Option<String>,

    /// Ask the desktop whether it would take the change, and apply nothing
    #[arg(long)]
    pub test_only: bool,

    /// How long to hold the change before the prior state is applied again, in seconds
    #[arg(long, value_name = "SECONDS", default_value_t = 5)]
    pub hold: u64,

    /// The interface to change the output through
    #[arg(long, value_enum, default_value_t)]
    pub route: RouteChoice,

    /// GNOME route: Apply and restore with Mutter's method `persistent`, which writes the user's monitor configuration, in the place of `temporary`
    #[arg(long)]
    pub persistent: bool,
}

/// The plan a command line names. A line that asks for no change, or for one
/// that is not well formed, is a usage error.
fn plan_of(args: &OutputSetArgs) -> Result<SetPlan, String> {
    if args.mode.is_none() && args.scale.is_none() && args.transform.is_none() {
        return Err("nothing to set: Give --mode, --scale or --transform".to_owned());
    }
    if let Some(scale) = args.scale
        && !(scale > 0.0 && scale <= 16.0)
    {
        return Err(format!(
            "--scale {scale} is not a scale: It has to be above 0"
        ));
    }
    Ok(SetPlan {
        output: args.output.clone(),
        mode: args
            .mode
            .as_deref()
            .map(wlr_output_management::parse_mode)
            .transpose()?,
        scale: args.scale,
        transform: args
            .transform
            .as_deref()
            .map(wlr_output_management::parse_transform)
            .transpose()?,
        test_only: args.test_only,
        hold: Duration::from_secs(args.hold),
    })
}

/// A way to change an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Wlr,
    Mutter,
    Kde,
}

impl Way {
    fn name(self) -> &'static str {
        match self {
            Self::Wlr => "wlr-output-management",
            Self::Mutter => "Mutter's DisplayConfig on the session bus",
            Self::Kde => "KWin's kde_output_management_v2",
        }
    }

    fn mechanism_id(self) -> &'static str {
        match self {
            Self::Wlr => wlr_output_management::SET.0,
            Self::Mutter => mutter_monitors_config::SET.0,
            Self::Kde => kde_output_management::SET.0,
        }
    }
}

/// The route a command goes through, and why that one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Route {
    way: Way,
    why: String,
}

/// What the session offers, as far as picking a route needs it.
struct Offered<'a> {
    globals: &'a [Global],
    /// Why there are no globals to read, when the registry could not be.
    no_registry: Option<&'a str>,
    /// Whether Mutter's bus name has an owner, or why that was not read.
    /// Not looked at when a Wayland interface was found.
    mutter_owned: Option<Result<bool, String>>,
}

/// Pick the route from what the session offers. A route that was asked for
/// by name is used whether or not it is offered: Its driver then reports
/// what is missing, which is the answer to the question that was asked.
fn choose_route(offered: &Offered<'_>, choice: RouteChoice) -> Result<Route, Fault> {
    let advertised = |interface: &str| offered.globals.iter().any(|g| g.interface == interface);
    let asked = |way: Way| Route {
        way,
        why: "it was asked for with --route".to_owned(),
    };
    match choice {
        RouteChoice::Wlr => return Ok(asked(Way::Wlr)),
        RouteChoice::Mutter => return Ok(asked(Way::Mutter)),
        RouteChoice::Kde => return Ok(asked(Way::Kde)),
        RouteChoice::Auto => {}
    }
    if advertised(wlr_output_management::MANAGER) {
        return Ok(Route {
            way: Way::Wlr,
            why: format!(
                "the compositor advertises {}",
                wlr_output_management::MANAGER
            ),
        });
    }
    if advertised(kde_output_management::MANAGEMENT) {
        return Ok(Route {
            way: Way::Kde,
            why: format!(
                "the compositor advertises {}",
                kde_output_management::MANAGEMENT
            ),
        });
    }
    let no_protocol = offered.no_registry.map_or_else(
        || {
            format!(
                "the compositor advertises neither {} nor {}",
                wlr_output_management::MANAGER,
                kde_output_management::MANAGEMENT
            )
        },
        |why| format!("no Wayland protocol can be used ({why})"),
    );
    let mutter = display_config::MUTTER.at.destination;
    match &offered.mutter_owned {
        Some(Ok(true)) => Ok(Route {
            way: Way::Mutter,
            why: format!("{no_protocol}, and the bus name {mutter} has an owner"),
        }),
        Some(Ok(false)) => Err(Fault::not_available(format!(
            "{no_protocol}, and the bus name {mutter} has no owner: This session offers none of \
             the three interfaces this command changes an output through"
        ))),
        Some(Err(why)) => Err(Fault::not_available(format!(
            "{no_protocol}, and whether {mutter} has an owner could not be read: {why}"
        ))),
        None => Err(Fault::failed(format!(
            "{no_protocol}, and the session bus was not asked for {mutter}"
        ))),
    }
}

/// Whether a set of globals holds an interface that changes outputs.
fn has_output_protocol(globals: &[Global]) -> bool {
    globals.iter().any(|g| {
        g.interface == wlr_output_management::MANAGER
            || g.interface == kde_output_management::MANAGEMENT
    })
}

/// Whether Mutter's display configuration is on the session bus. Nothing is
/// started to find out.
async fn mutter_owned() -> Result<bool, String> {
    let owned = async {
        let conn = dbus::connect(Bus::Session).await?;
        dbus::name_owner(&conn, display_config::MUTTER.at.destination).await
    };
    owned
        .await
        .map(|owner| owner.is_some())
        .map_err(|fault: Fault| fault.message)
}

/// Read what the session offers and pick the route. The registry read blocks
/// on the display socket, so it runs on a blocking task. The bus is asked
/// only when no Wayland interface is there.
async fn route_for(choice: RouteChoice) -> Result<Route, Fault> {
    if choice != RouteChoice::Auto {
        let nothing = Offered {
            globals: &[],
            no_registry: None,
            mutter_owned: None,
        };
        return choose_route(&nothing, choice);
    }
    let read = tokio::task::spawn_blocking(wayland::enumerate_globals)
        .await
        .map_err(|e| Fault::failed(format!("the registry task did not finish: {e}")))?;
    // A session with no Wayland display has no Wayland protocol, and its
    // display configuration may still be on the bus.
    let (globals, no_registry) = match read {
        Ok(globals) => (globals, None),
        Err(fault) if fault.kind == FaultKind::NotAvailable => (Vec::new(), Some(fault.message)),
        Err(fault) => return Err(fault),
    };
    let mutter_owned = if has_output_protocol(&globals) {
        None
    } else {
        Some(mutter_owned().await)
    };
    choose_route(
        &Offered {
            globals: &globals,
            no_registry: no_registry.as_deref(),
            mutter_owned,
        },
        choice,
    )
}

/// The driver of a route.
fn driver_of(
    route: &Route,
    plan: SetPlan,
    args: &OutputSetArgs,
    bounds: &Bounds,
) -> Result<Box<dyn Dissector>, Fault> {
    // Only Mutter has a method that writes the configuration to disk, and
    // the flag would be quietly ignored on the other two.
    if args.persistent && route.way != Way::Mutter {
        return Err(Fault::failed(format!(
            "--persistent applies to the GNOME route only, and the route is {}: Neither Wayland \
             protocol has a way to apply a configuration for now only",
            route.way.name()
        )));
    }
    let window = Arc::clone(&bounds.window);
    Ok(match route.way {
        Way::Wlr => wlr_output_management::driver(plan, window),
        Way::Kde => kde_output_management::driver(plan, window),
        Way::Mutter => mutter_monitors_config::driver(
            MutterPlan {
                set: plan,
                persistent: args.persistent,
            },
            window,
        ),
    })
}

/// What the command adds to the capture about the choice it made.
#[derive(Debug, serde::Serialize)]
struct RouteTaken {
    interface: &'static str,
    mechanism_id: &'static str,
    chosen_because: String,
}

#[derive(Debug, serde::Serialize)]
struct SetDocument {
    route: RouteTaken,
    #[serde(flatten)]
    set: summary::SetSummary,
}

/// `output set`: Test, apply, hold and restore, write the capture, and say
/// what the desktop answered.
pub(crate) async fn run(args: &OutputSetArgs, sink: &CaptureSink, bounds: &Bounds) -> Result<()> {
    let plan = match plan_of(args) {
        Ok(plan) => plan,
        Err(why) => {
            clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
        }
    };
    let route = route_for(args.route).await?;
    if !sink.json {
        println!("=== Output, set through {} ===", route.way.name());
        println!("Route: {} ({})", route.way.name(), route.why);
        if plan.test_only {
            println!("The change is tested and not applied.\n");
        } else {
            println!(
                "The change is tested where the interface has a test, applied, held for {} \
                 seconds and then put back.\n",
                args.hold
            );
        }
    }
    let mut driver = driver_of(&route, plan, args, bounds)?;
    let budget = bounds.working_time();
    let taken = dissector::capture_within("dsido", driver.as_mut(), &budget).await;
    let document = SetDocument {
        route: RouteTaken {
            interface: route.way.name(),
            mechanism_id: route.way.mechanism_id(),
            chosen_because: route.why.clone(),
        },
        set: summary::set_summary(&taken.capture.records),
    };
    if !sink.emit(&taken.capture.with_summary(&document))? {
        print!("{}", summary::set_text(&document.set));
        print!("{}", summary::change_text(&taken.capture.records));
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> OutputSetArgs {
        OutputSetArgs {
            output: None,
            mode: None,
            scale: None,
            transform: None,
            test_only: false,
            hold: 5,
            route: RouteChoice::Auto,
            persistent: false,
        }
    }

    #[test]
    fn a_line_that_asks_for_no_change_is_refused_before_anything_is_opened() {
        assert!(plan_of(&args()).unwrap_err().contains("--mode"));
        for scale in [0.0, -1.0, f64::NAN, 100.0] {
            let bad = OutputSetArgs {
                scale: Some(scale),
                ..args()
            };
            assert!(plan_of(&bad).is_err(), "{scale}");
        }
        let bad_mode = OutputSetArgs {
            mode: Some("big".to_owned()),
            ..args()
        };
        assert!(plan_of(&bad_mode).unwrap_err().contains("WIDTHxHEIGHT"));
    }

    #[test]
    fn the_plan_holds_what_the_line_named() {
        let plan = plan_of(&OutputSetArgs {
            output: Some("DP-1".to_owned()),
            mode: Some("1920x1080@60".to_owned()),
            scale: Some(1.5),
            transform: Some("90".to_owned()),
            test_only: true,
            hold: 2,
            ..args()
        })
        .unwrap();
        assert_eq!(plan.output.as_deref(), Some("DP-1"));
        assert_eq!(plan.mode.unwrap().refresh, Some(60_000));
        assert_eq!((plan.scale, plan.transform), (Some(1.5), Some(1)));
        assert!(plan.test_only);
        assert_eq!(plan.hold, Duration::from_secs(2));
    }

    fn global(interface: &str) -> Global {
        Global {
            name: 30,
            interface: interface.to_owned(),
            version: 4,
        }
    }

    fn offered(globals: &[Global], mutter_owned: Option<Result<bool, String>>) -> Offered<'_> {
        Offered {
            globals,
            no_registry: None,
            mutter_owned,
        }
    }

    #[test]
    fn the_route_is_the_interface_the_session_has_and_says_why() {
        let sway = [global("wl_output"), global("zwlr_output_manager_v1")];
        let route = choose_route(&offered(&sway, None), RouteChoice::Auto).unwrap();
        assert_eq!(route.way, Way::Wlr);
        assert!(route.why.contains("zwlr_output_manager_v1"));

        let kwin = [
            global("kde_output_management_v2"),
            global("kde_output_device_registry_v2"),
        ];
        let route = choose_route(&offered(&kwin, None), RouteChoice::Auto).unwrap();
        assert_eq!(route.way, Way::Kde);
        assert_eq!(route.way.mechanism_id(), "set-kde-output");

        // GNOME advertises neither protocol, and its interface is on the bus.
        let gnome = [global("wl_output")];
        let route = choose_route(&offered(&gnome, Some(Ok(true))), RouteChoice::Auto).unwrap();
        assert_eq!(route.way, Way::Mutter);
        assert_eq!(route.way.mechanism_id(), "set-mutter-display-config");
        assert!(route.why.contains("org.gnome.Mutter.DisplayConfig"));
        assert!(has_output_protocol(&kwin) && !has_output_protocol(&gnome));
    }

    #[test]
    fn a_session_with_no_route_is_told_so_and_a_named_route_is_taken_as_named() {
        let bare = [global("wl_output")];
        let none = choose_route(&offered(&bare, Some(Ok(false))), RouteChoice::Auto).unwrap_err();
        assert_eq!(none.kind, FaultKind::NotAvailable);
        assert!(
            none.message.contains("none of the three"),
            "{}",
            none.message
        );
        let unread = choose_route(
            &offered(&bare, Some(Err("no session bus".to_owned()))),
            RouteChoice::Auto,
        )
        .unwrap_err();
        assert!(unread.message.contains("no session bus"));

        // No Wayland display at all, and Mutter on the bus.
        let headless = Offered {
            globals: &[],
            no_registry: Some("no Wayland display"),
            mutter_owned: Some(Ok(true)),
        };
        let route = choose_route(&headless, RouteChoice::Auto).unwrap();
        assert_eq!(route.way, Way::Mutter);
        assert!(route.why.contains("no Wayland display"));

        for (choice, way) in [
            (RouteChoice::Wlr, Way::Wlr),
            (RouteChoice::Mutter, Way::Mutter),
            (RouteChoice::Kde, Way::Kde),
        ] {
            let route = choose_route(&offered(&[], None), choice).unwrap();
            assert_eq!(route.way, way);
            assert!(route.why.contains("--route"));
        }
    }
}
