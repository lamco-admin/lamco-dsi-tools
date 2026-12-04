//! `input routes`: What this desktop advertises for input, in both
//! directions, without sending or capturing any.
//!
//! Nothing here is a dissector of its own. The command runs the dissectors
//! that read what a route needs (the Wayland registry for the wlroots virtual
//! devices, the portal for `RemoteDesktop` and `InputCapture`, the kernel's
//! uinput node and device list, and what of libei is installed) and prints
//! the input part of the health summary of that capture, so that what it
//! says about a route is the same thing `dsitell health` says.

use anyhow::Result;
use serde::Serialize;

use super::{kernel_input, libei_install};
use crate::capture::{CaptureSink, Need};
use crate::dissect::protocols::{portal, wayland_registry};
use crate::dissector::Dissector;
use crate::lens::health::{self, Function, FunctionHealth};

/// The command's summary: The input function as the health summary gives it.
#[derive(Serialize)]
struct InputRoutes<'a> {
    input: &'a FunctionHealth,
}

/// Run the dissectors a route's presence is read from. One that cannot run
/// here is listed with the reason, and the routes it would have shown are
/// then reported as not examined.
pub(crate) async fn run(tool: &'static str, sink: &CaptureSink) -> Result<()> {
    let candidates: Vec<(Need, Box<dyn Dissector>)> = vec![
        (Need::Nothing, kernel_input::dissector()),
        (Need::Nothing, libei_install::dissector()),
        (Need::WaylandSocket, wayland_registry::dissector()),
        // The portal is read as it is found: This command starts nothing.
        (
            Need::SessionBus,
            portal::dissector(std::time::Duration::ZERO, None),
        ),
    ];
    let capture = crate::observe::observe_each(tool, candidates).await;
    let summary = health::interpret(&capture);
    let Some(input) = summary
        .functions
        .iter()
        .find(|function| function.function == Function::Input)
    else {
        anyhow::bail!("the health summary holds no input function");
    };
    if !sink.emit(&capture.with_summary(&InputRoutes { input }))? {
        print_routes(input);
    }
    Ok(())
}

/// What the command prints: The input function, with each route once.
pub(crate) fn print_routes(input: &health::FunctionHealth) {
    println!("=== Input routes on this desktop ===");
    println!(
        "Read from what the compositor, the portal and the kernel advertise. Nothing was sent \
         and nothing was captured.\n"
    );
    print!("{}", health::function_text(input));
    println!(
        "\n`dsido` sends input through a route (eis, wlr, kernel), `dsisee input witness` \
         records what a window receives, and `dsisee input capture` opens an InputCapture \
         session."
    );
}
