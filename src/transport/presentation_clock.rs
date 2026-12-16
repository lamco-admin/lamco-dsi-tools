//! The clock the compositor names for its presentation times.
//!
//! `wp_presentation` says, in its `clock_id` event, which POSIX clock the
//! times it reports are on. A screen cast's buffers carry a `pts` that names
//! no clock, and a compositor that stamps it from its presentation clock
//! gives a time that can be set against the instrument's own arrival stamp
//! only when that clock is the one the instrument stamps with. This binds the
//! global, reads that one event and lets the connection go: It makes no
//! surface and asks for no feedback.

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::presentation_time::client::wp_presentation::{self, WpPresentation};

use super::{Fault, wayland};

/// What the compositor said.
#[derive(Default)]
struct Named {
    clock_id: Option<u32>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Named {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: wayland_client::protocol::wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpPresentation, ()> for Named {
    fn event(
        state: &mut Self,
        _proxy: &WpPresentation,
        event: wp_presentation::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            state.clock_id = Some(clk_id);
        }
    }
}

/// The POSIX clock id the compositor of the session's display names for its
/// presentation times. This blocks, for at most one round trip's wait: Call
/// it from a blocking task.
///
/// Not available where there is no display or the compositor offers no
/// `wp_presentation`, and failed where it offers it and names no clock.
pub(crate) fn read() -> Result<u32, Fault> {
    let mut display = wayland::connect::<Named>()?;
    let _presentation: WpPresentation = display.bind(1..=1, ())?;
    let mut named = Named::default();
    if let Some(unanswered) = display.roundtrip_within(
        &mut named,
        "the clock wp_presentation names for presentation times",
        || false,
    )? {
        return Err(unanswered.fault());
    }
    named.clock_id.ok_or_else(|| {
        Fault::failed("the compositor sent no clock_id event after wp_presentation was bound")
    })
}
