//! Whether the outputs are powered, as `wlr-output-power-management` says it,
//! watched beside a command that records for a window.
//!
//! A session that goes idle has its display switched off, and a capture route
//! then delivers little or nothing. Of the interfaces the toolkit has types
//! for, one reports an output's power: `zwlr_output_power_manager_v1`, which
//! hands out one `zwlr_output_power_v1` for an output, and that object sends
//! `mode` with `on` or `off` when it is made and at every change. Where the
//! compositor does not advertise the manager the power is recorded as not
//! read, with that reason. `KWin`'s own `org_kde_kwin_dpms` is not read.
//!
//! The watch is a Wayland client of its own, on its own thread. It binds the
//! manager and each `wl_output`, asks for each output's power object and
//! listens. It sends `get_output_power` and nothing else: The interface's
//! `set_mode`, which switches an output on or off, is never called, and a
//! test in this file fails if the code names it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_manager_v1::{
    self, ZwlrOutputPowerManagerV1,
};
use wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_v1::{
    self, ZwlrOutputPowerV1,
};

use super::session_watch::{MECHANISM, power_watch_record};
use crate::record::{Kind, Native, Record};
use crate::timing;
use crate::transport::wayland;

const WL_OUTPUT: &str = "wl_output";

/// The member of one `mode` event of an output's power object.
const POWER_MODE_MEMBER: &str = "output_power_mode";

/// The version of `wl_output` that has the output's name.
const WL_OUTPUT_VERSION: u32 = 4;

/// How long one look at the display lasts, which is how soon the watch
/// notices that it was told to end.
const LOOK: Duration = Duration::from_millis(100);

/// The protocol's two modes, by their numbers in its definition.
const MODES: [(u32, &str); 2] = [(0, "off"), (1, "on")];

type Shared = Arc<Mutex<Vec<Record>>>;

struct Watch {
    shared: Shared,
    /// The name each output sent, by its global.
    names: Vec<(u32, String)>,
    /// Held so that the objects live as long as the watch does.
    held: Vec<(WlOutput, ZwlrOutputPowerV1)>,
}

impl Watch {
    fn push(&self, record: Record) {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(record);
    }

    fn output_fields(&self, global: u32) -> Vec<(String, Native)> {
        let mut fields = vec![("global".to_owned(), Native::U32(global))];
        if let Some((_, name)) = self.names.iter().find(|(known, _)| *known == global) {
            fields.push(("name".to_owned(), Native::Str(name.clone())));
        }
        fields
    }
}

/// A mode as the protocol sent it, with the name its definition gives the
/// number. A number the definition does not hold gets no name.
fn mode_native(raw: u32) -> Native {
    let mut fields = vec![("raw".to_owned(), Native::U32(raw))];
    if let Some((_, name)) = MODES.iter().find(|(value, _)| *value == raw) {
        fields.push(("name".to_owned(), Native::Str((*name).to_owned())));
    }
    Native::Map(fields)
}

/// The record of one `mode` event, or of a `failed` one.
fn mode_record(mut fields: Vec<(String, Native)>, mode: Option<u32>, arrival_ns: u64) -> Record {
    match mode {
        Some(raw) => fields.push(("mode".to_owned(), mode_native(raw))),
        None => fields.push((
            "mode".to_owned(),
            Native::not_read(
                "the compositor sent `failed` for this output's power object: The output is \
                 gone, has no power management, or another client controls it",
            ),
        )),
    }
    Record::observed_at(
        MECHANISM,
        POWER_MODE_MEMBER,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    )
}

impl Dispatch<WlRegistry, GlobalListContents> for Watch {
    fn event(
        _state: &mut Self,
        _registry: &WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        // An output that appears while the watch runs is not followed: The
        // watch is of the outputs the run began with.
    }
}

impl Dispatch<WlOutput, u32> for Watch {
    fn event(
        state: &mut Self,
        _proxy: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.names.retain(|(known, _)| known != global);
            state.names.push((*global, name));
        }
    }
}

impl Dispatch<ZwlrOutputPowerManagerV1, ()> for Watch {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrOutputPowerManagerV1,
        _event: zwlr_output_power_manager_v1::Event,
        (): &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        // The manager has no event.
    }
}

impl Dispatch<ZwlrOutputPowerV1, u32> for Watch {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrOutputPowerV1,
        event: zwlr_output_power_v1::Event,
        global: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        let mode = match event {
            zwlr_output_power_v1::Event::Mode { mode } => Some(match mode {
                WEnum::Value(mode) => mode as u32,
                WEnum::Unknown(raw) => raw,
            }),
            zwlr_output_power_v1::Event::Failed => None,
            _ => return,
        };
        state.push(mode_record(state.output_fields(*global), mode, arrival_ns));
    }
}

/// Run the watch until it is told to stop. This blocks on the display
/// socket, and runs on a blocking task.
fn run(shared: &Shared, stop: &AtomicBool) {
    let say = |watching: Result<usize, &str>| {
        shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(power_watch_record(watching, timing::monotonic_now_ns()));
    };
    let mut display = match wayland::connect::<Watch>() {
        Ok(display) => display,
        Err(fault) => return say(Err(&fault.to_string())),
    };
    let manager: ZwlrOutputPowerManagerV1 = match display.bind(1..=1, ()) {
        Ok(manager) => manager,
        Err(fault) => return say(Err(&fault.to_string())),
    };
    let qh = display.handle();
    let mut state = Watch {
        shared: Arc::clone(shared),
        names: Vec::new(),
        held: Vec::new(),
    };
    let outputs: Vec<WlOutput> = display
        .advertised()
        .into_iter()
        .filter(|global| global.interface == WL_OUTPUT)
        .map(|global| {
            let output: WlOutput = display.globals.registry().bind(
                global.name,
                global.version.min(WL_OUTPUT_VERSION),
                &qh,
                global.name,
            );
            (global.name, output)
        })
        .map(|(global, output)| {
            let power = manager.get_output_power(&output, &qh, global);
            state.held.push((output.clone(), power));
            output
        })
        .collect();
    // The names arrive in this round trip, before the first mode is recorded
    // with one.
    let answered = display.roundtrip_within(&mut state, "the power of the outputs", || {
        stop.load(Ordering::Relaxed)
    });
    match answered {
        Ok(None) => say(Ok(outputs.len())),
        Ok(Some(unanswered)) => return say(Err(&unanswered.fault().to_string())),
        Err(fault) => return say(Err(&fault.to_string())),
    }
    while !stop.load(Ordering::Relaxed) {
        if display.dispatch_once(&mut state, LOOK, &[]).is_err() {
            break;
        }
    }
}

/// A watch of the outputs' power that is running.
pub(crate) struct PowerWatch {
    stop: Arc<AtomicBool>,
    shared: Shared,
    running: tokio::task::JoinHandle<()>,
}

/// Begin watching the power of the outputs.
pub(crate) fn begin() -> PowerWatch {
    let stop = Arc::new(AtomicBool::new(false));
    let shared: Shared = Arc::default();
    let running = tokio::task::spawn_blocking({
        let (stop, shared) = (Arc::clone(&stop), Arc::clone(&shared));
        move || run(&shared, &stop)
    });
    PowerWatch {
        stop,
        shared,
        running,
    }
}

impl PowerWatch {
    /// What the watch has recorded since it was last asked.
    pub(crate) fn take(&self) -> Vec<Record> {
        std::mem::take(&mut *self.shared.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// End the watch and take what it still held.
    pub(crate) async fn end(mut self) -> Vec<Record> {
        self.stop.store(true, Ordering::Relaxed);
        // A thread that did not finish has nothing more to hand back.
        let _ = (&mut self.running).await;
        self.take()
    }
}

impl Drop for PowerWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_is_recorded_in_the_protocols_words_with_the_outputs_name() {
        let fields = vec![
            ("global".to_owned(), Native::U32(47)),
            ("name".to_owned(), Native::Str("DP-1".to_owned())),
        ];
        let off = mode_record(fields.clone(), Some(0), 9);
        assert_eq!(off.mechanism_id, "session-state");
        assert_eq!(off.member, POWER_MODE_MEMBER);
        assert_eq!(off.field("name").and_then(Native::as_str), Some("DP-1"));
        assert_eq!(
            off.payload.at(&["mode", "name"]).and_then(Native::as_str),
            Some("off")
        );
        let on = mode_record(fields.clone(), Some(1), 9);
        assert_eq!(
            on.payload.at(&["mode", "name"]).and_then(Native::as_str),
            Some("on")
        );
        let failed = mode_record(fields, None, 9);
        assert!(
            failed
                .field("mode")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("failed"))
        );
    }

    #[test]
    fn the_watch_never_sets_an_outputs_power() {
        let code = include_str!("output_power.rs")
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let request = [".set", "_mode("].concat();
        assert!(!code.contains(&request), "the watch calls set_mode");
    }
}
