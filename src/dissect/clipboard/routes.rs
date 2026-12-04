//! `clipboard routes`: Which routes to the clipboard this desktop offers,
//! without a dialog and without reading any content.
//!
//! Nothing here is a dissector of its own. The command runs the dissectors a
//! route's presence is read from (the Wayland registry for the two
//! data-control managers, the portal for its Clipboard interface, and in a
//! build with the clipboard feature the two data-control clients, which bind
//! their manager and record what the selections offer) and prints the
//! clipboard part of the health summary of that capture, so that what it says
//! about a route is the same thing `dsitell health` says.

use anyhow::Result;
use serde::Serialize;

use crate::capture::{CaptureSink, Need};
use crate::dissect::protocols::{portal, wayland_registry};
use crate::dissector::Dissector;
use crate::lens::health::{self, Function, FunctionHealth};
use crate::observe;

/// The command's summary: The clipboard function as the health summary gives
/// it.
#[derive(Serialize)]
struct ClipboardRoutes<'a> {
    clipboard: &'a FunctionHealth,
}

pub(crate) async fn run(tool: &'static str, sink: &CaptureSink) -> Result<()> {
    #[cfg_attr(
        not(feature = "clipboard"),
        expect(
            unused_mut,
            reason = "the two data-control dissectors are added in a build with the clipboard \
                      feature"
        )
    )]
    let mut candidates: Vec<(Need, Box<dyn Dissector>)> = vec![
        (Need::WaylandSocket, wayland_registry::dissector()),
        // The portal is read as it is found: This command starts nothing.
        (
            Need::SessionBus,
            portal::dissector(std::time::Duration::ZERO, None),
        ),
    ];
    #[cfg(feature = "clipboard")]
    candidates.extend([
        (Need::WaylandSocket, super::route::ext_dissector()),
        (Need::WaylandSocket, super::route::wlr_dissector()),
    ]);
    let capture = observe::observe_each(tool, candidates).await;
    let summary = health::interpret(&capture);
    let Some(clipboard) = summary
        .functions
        .iter()
        .find(|function| function.function == Function::Clipboard)
    else {
        anyhow::bail!("the health summary holds no clipboard function");
    };
    if !sink.emit(&capture.with_summary(&ClipboardRoutes { clipboard }))? {
        print_routes(clipboard);
    }
    Ok(())
}

/// What the command prints: The clipboard function, with each route once.
pub(crate) fn print_routes(clipboard: &health::FunctionHealth) {
    println!("=== Clipboard routes on this desktop ===");
    println!(
        "Read from what the compositor and the portal advertise. No content was read and \
         nothing was set.\n"
    );
    print!("{}", health::function_text(clipboard));
    println!(
        "\n`dsisee clipboard observe` records the selections through a route, and reads their \
         content with --read; `dsido clipboard set` puts marked content on the clipboard; \
         `dsitell clipboard` pairs the two."
    );
}
