//! What the two capture-protocol dissectors share: the plan of one capture
//! run, and how an output is named and chosen.
//!
//! Neither capture protocol names outputs. Both take a `wl_output`, and a
//! `wl_output` tells its name only to a client that has bound it, so both
//! dissectors bind every output and record the naming events they receive.

use std::sync::Arc;
use std::time::Duration;

use wayland_client::Dispatch;
use wayland_client::protocol::wl_output::WlOutput;

use super::buffer_kind::BufferKind;
use super::drm_modifier::ModifierChoice;
use super::pipewire_stream::HoldPlan;
use super::pixel_formats::PixelFormats;
use crate::cli::RequestedWindow;
use crate::record::{Kind, Native, Phase, Record, Resource};
use crate::timing::{ClockSource, Stamp};
use crate::transport::{Fault, wayland};

/// What one capture run is to do.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one choice of a command line, carried as it was given; none depends on \
              another, so no state machine stands behind them"
)]
#[derive(Debug, Clone)]
pub(crate) struct CapturePlan {
    pub duration: Duration,
    /// Where the capture's time is counted as a window the command was asked
    /// for, and where it is told to end early.
    pub window: Arc<RequestedWindow>,
    /// The output to capture, by its `wl_output` name. Nothing means the first
    /// output the compositor advertises.
    pub output: Option<String>,
    /// Capture every output the compositor advertises, one after the other,
    /// each for the duration and up to the frame limit. It is what `observe`
    /// does, so that a machine with two monitors is seen whole, and applies
    /// only where no output and no window is named.
    pub every_output: bool,
    /// ext-image-copy-capture only: Capture a window in the place of an
    /// output, the toplevel whose app id, title or identifier this is.
    pub capture_window: Option<String>,
    /// ext-image-copy-capture only: Also open the session of the cursor's
    /// image over the source, and capture its frames.
    pub capture_cursor: bool,
    /// Stop after this many frames. Nothing means run for the duration.
    pub frame_limit: Option<u64>,
    /// Read each buffer's pixels and look for a screen marker in them. Off
    /// unless a command was asked to with `--read-markers`: Without it no
    /// buffer's contents are touched.
    pub read_markers: bool,
    /// The portal route only: Offer the stream's producer memory formats and
    /// no DMA-BUF, so that the buffers are ones the instrument can read.
    #[cfg_attr(
        not(any(test, feature = "pipewire")),
        expect(
            dead_code,
            reason = "read by the client of a screen cast's stream, which is in a build only \
                      with the pipewire feature"
        )
    )]
    pub memory_buffers: bool,
    /// The portal route only: Which DRM format modifiers the stream offers
    /// with its DMA-BUF formats.
    #[cfg_attr(
        not(any(test, feature = "pipewire")),
        expect(
            dead_code,
            reason = "read by the client of a screen cast's stream, which is in a build only \
                      with the pipewire feature"
        )
    )]
    pub modifiers: ModifierChoice,
    /// The portal route only: The pixel formats the stream offers, the one
    /// preferred first, which `--pixel-formats` names.
    #[cfg_attr(
        not(any(test, feature = "pipewire")),
        expect(
            dead_code,
            reason = "read by the client of a screen cast's stream, which is in a build only \
                      with the pipewire feature"
        )
    )]
    pub pixel_formats: PixelFormats,
    /// The portal route only: Keep buffers the stream gives for a while
    /// before giving them back, which `--hold-buffers` asks for.
    #[cfg_attr(
        not(any(test, feature = "pipewire")),
        expect(
            dead_code,
            reason = "read by the client of a screen cast's stream, which is in a build only \
                      with the pipewire feature"
        )
    )]
    pub hold: Option<HoldPlan>,
    /// Read a linear DMA-BUF through the helper crate's own mapping: On the
    /// portal route one the client library left unmapped, and on
    /// ext-image-copy-capture one the instrument allocated. On unless a
    /// command was asked not to with `--no-dmabuf-map`, and nothing without
    /// `read_markers`, but the hash of a cursor's image.
    pub dmabuf_map: bool,
    /// ext-image-copy-capture only: The kind of buffer the instrument makes
    /// for the frames, which `--buffers` names.
    pub buffers: BufferKind,
}

impl CapturePlan {
    /// The plan `observe` runs: Three frames of each output, two seconds at
    /// most for each.
    pub(crate) fn unattended(window: Arc<RequestedWindow>) -> Self {
        Self {
            duration: Duration::from_secs(2),
            window,
            output: None,
            every_output: true,
            capture_window: None,
            capture_cursor: false,
            frame_limit: Some(3),
            read_markers: false,
            memory_buffers: false,
            modifiers: ModifierChoice::Auto,
            pixel_formats: PixelFormats::default(),
            hold: None,
            dmabuf_map: true,
            buffers: BufferKind::Shm,
        }
    }

    pub(crate) fn within_limit(&self, serial: u64) -> bool {
        self.frame_limit.is_none_or(|limit| serial < limit)
    }

    /// Whether the capture of one source goes on to its frame numbered
    /// `serial`, counted from zero for each source: The deadline has not
    /// passed, the frame limit is not reached, and the command has not been
    /// told to end.
    pub(crate) fn goes_on(&self, deadline: std::time::Instant, serial: u64) -> bool {
        std::time::Instant::now() < deadline && !self.window.is_cut() && self.within_limit(serial)
    }
}

/// The instrument-arrival stamp: the only time a member has when the protocol
/// gave it none of its own.
pub(crate) fn observed(arrival_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns: arrival_ns,
        role: "observed".to_owned(),
    }
}

/// A `wl_output` event that names the output. The capture protocols have no
/// names of their own, so these are what `--output` is matched against.
#[derive(Debug, Clone)]
pub(crate) enum OutputMember {
    Name { name: String },
    Description { description: String },
}

#[must_use]
pub(crate) fn output_member_record(
    mechanism: (&'static str, &'static str),
    m: &OutputMember,
    global: u32,
    arrival_ns: u64,
) -> Record {
    let (member, key, value) = match m {
        OutputMember::Name { name } => ("wl_output.name", "name", name),
        OutputMember::Description { description } => {
            ("wl_output.description", "description", description)
        }
    };
    let mut record = Record::observed_at(
        mechanism,
        member,
        Kind::Event,
        Native::Map(vec![(key.to_owned(), Native::Str(value.clone()))]),
        arrival_ns,
    );
    record.resource = Some(Resource {
        kind: "output".to_owned(),
        id: u64::from(global),
        phase: Phase::Updated,
    });
    record
}

/// An output the compositor advertises, with the name it gave if it gave one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeenOutput {
    pub global: u32,
    pub name: Option<String>,
}

/// Pick the output to capture. Without a name it is the first one advertised.
/// With a name it is the output of that name, and a name no output has is an
/// answer of its own: the outputs that do exist are listed.
pub(crate) fn choose_output<'a>(
    outputs: &'a [SeenOutput],
    wanted: Option<&str>,
) -> Result<&'a SeenOutput, Fault> {
    let Some(wanted) = wanted else {
        return outputs
            .first()
            .ok_or_else(|| Fault::not_available("the compositor advertises no wl_output"));
    };
    outputs
        .iter()
        .find(|o| o.name.as_deref() == Some(wanted))
        .ok_or_else(|| {
            let names: Vec<&str> = outputs
                .iter()
                .map(|o| o.name.as_deref().unwrap_or("(sent no name)"))
                .collect();
            Fault::not_available(format!(
                "no output is named `{wanted}`. Outputs advertised: {}",
                if names.is_empty() {
                    "none".to_owned()
                } else {
                    names.join(", ")
                }
            ))
        })
}

/// The outputs a plan captures: The one it names, every one where it asks
/// for that and names none, and otherwise the first the compositor
/// advertises.
pub(crate) fn outputs_to_capture<'a>(
    outputs: &'a [SeenOutput],
    plan: &CapturePlan,
) -> Result<Vec<&'a SeenOutput>, Fault> {
    if plan.every_output && plan.output.is_none() && !outputs.is_empty() {
        return Ok(outputs.iter().collect());
    }
    choose_output(outputs, plan.output.as_deref()).map(|one| vec![one])
}

/// Bind every output the compositor advertises. Version 4 is the first that
/// sends a name. The caller dispatches the events that follow.
pub(crate) fn bind_every_output<State>(display: &wayland::Session<State>) -> Vec<(u32, WlOutput)>
where
    State: Dispatch<WlOutput, u32> + 'static,
{
    let qh = display.handle();
    display
        .advertised()
        .into_iter()
        .filter(|g| g.interface == "wl_output")
        .map(|g| {
            let proxy = display
                .globals
                .registry()
                .bind(g.name, 4.min(g.version), &qh, g.name);
            (g.name, proxy)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outputs(names: &[Option<&str>]) -> Vec<SeenOutput> {
        names
            .iter()
            .zip(60u32..)
            .map(|(name, global)| SeenOutput {
                global,
                name: name.map(str::to_owned),
            })
            .collect()
    }

    #[test]
    fn without_a_name_the_first_output_is_captured() {
        let seen = outputs(&[Some("DP-1"), Some("HDMI-A-1")]);
        assert_eq!(choose_output(&seen, None).unwrap().global, 60);
    }

    #[test]
    fn an_output_is_selected_by_the_name_it_gave() {
        let seen = outputs(&[Some("DP-1"), Some("HDMI-A-1")]);
        let chosen = choose_output(&seen, Some("HDMI-A-1")).unwrap();
        assert_eq!(chosen.global, 61);
        assert_eq!(chosen.name.as_deref(), Some("HDMI-A-1"));
    }

    #[test]
    fn a_name_no_output_has_is_not_available_and_lists_the_ones_that_exist() {
        use crate::transport::FaultKind;

        let seen = outputs(&[Some("DP-1"), None]);
        let fault = choose_output(&seen, Some("eDP-1")).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("`eDP-1`"));
        assert!(fault.message.contains("DP-1, (sent no name)"));

        // The first output is never used in place of the one asked for.
        assert!(choose_output(&[], Some("DP-1")).is_err());
        assert_eq!(
            choose_output(&[], None).unwrap_err().kind,
            FaultKind::NotAvailable
        );
    }

    #[test]
    fn an_output_name_event_is_recorded_against_its_global_for_either_protocol() {
        for mechanism in [
            ("ext-image-copy", "capture.ext_image_copy"),
            ("wlr-screencopy", "capture.wlr_screencopy"),
        ] {
            let record = output_member_record(
                mechanism,
                &OutputMember::Name {
                    name: "DP-1".to_owned(),
                },
                61,
                20,
            );
            assert_eq!(record.mechanism_id, mechanism.0);
            assert_eq!(record.member, "wl_output.name");
            assert_eq!(record.field("name").and_then(Native::as_str), Some("DP-1"));
            assert_eq!(record.resource.as_ref().map(|r| r.id), Some(61));
        }
    }

    #[test]
    fn the_unattended_plan_is_three_frames_in_two_seconds() {
        let plan = CapturePlan::unattended(Arc::default());
        assert!(plan.within_limit(2));
        assert!(!plan.within_limit(3));
        assert_eq!(plan.duration, Duration::from_secs(2));
        // Observing unattended reads no buffer's contents.
        assert!(!plan.read_markers && !plan.memory_buffers);
        assert_eq!(plan.modifiers, ModifierChoice::Auto);
        assert_eq!(plan.pixel_formats, PixelFormats::default());
        assert_eq!(plan.hold, None);
    }

    fn plan(output: Option<&str>, every_output: bool) -> CapturePlan {
        CapturePlan {
            output: output.map(str::to_owned),
            every_output,
            ..CapturePlan::unattended(Arc::default())
        }
    }

    #[test]
    fn every_output_is_captured_only_where_that_is_asked_and_none_is_named() {
        let seen = outputs(&[Some("DP-1"), Some("HDMI-A-1")]);
        let globals = |plan: &CapturePlan| -> Vec<u32> {
            outputs_to_capture(&seen, plan)
                .unwrap()
                .iter()
                .map(|output| output.global)
                .collect()
        };
        assert_eq!(globals(&plan(None, true)), [60, 61]);
        assert_eq!(globals(&plan(None, false)), [60]);
        // A name is one output, whatever else was asked.
        assert_eq!(globals(&plan(Some("HDMI-A-1"), true)), [61]);
        // What `observe` runs covers them all.
        assert!(CapturePlan::unattended(Arc::default()).every_output);
        // No output at all is still the answer it was.
        assert!(outputs_to_capture(&[], &plan(None, true)).is_err());
    }
}
