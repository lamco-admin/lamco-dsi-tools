//! `dsido clipboard set`: Put marked content on the clipboard and hold it.
//!
//! The command makes content the instrument holds the selection, through the
//! route the desktop offers, and holds it for a while: A selection lives as
//! long as the client that owns it. While it is held, every time a reader
//! asks for the content is recorded, with when it was asked and when the
//! content had been written. What the capture holds of the content is its
//! length and its SHA-256, which is what `dsitell clipboard` finds it by in a
//! watcher's capture.
//!
//! This changes the machine: Whatever was on the clipboard is replaced, and
//! it is not put back, since it belonged to another client. That is why the
//! command is here and not in `dsisee`.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;

use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::dissect::clipboard::content::TEXT_MIME_TYPES;
use crate::dissect::clipboard::data_control::{self, Protocol, SetPlan, Which};
use crate::dissect::clipboard::route::{self, RouteArgs, RouteTaken, Way};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::clipboard as summary;
use crate::record::Record;
use crate::timing;
use crate::transport::Fault;

/// Arguments for `clipboard set`.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct ClipboardSetArgs {
    /// The text to put on the clipboard (default: a marker this command makes up)
    pub text: Option<String>,

    /// Set the primary selection, which a middle click pastes, and not the clipboard
    #[arg(long)]
    pub primary: bool,

    /// Make the content this many bytes long, by repeating it
    #[arg(long, value_name = "BYTES")]
    pub size: Option<usize>,

    /// A mime type to offer the content as; may be given more than once (default: the text types)
    #[arg(long = "mime", value_name = "TYPE")]
    pub mime_types: Vec<String>,

    /// How long to hold the selection, in seconds
    #[arg(long, value_name = "SECONDS", default_value_t = 10)]
    pub hold: u64,

    /// Also store the first bytes of the content in the capture (default: none)
    #[arg(long, value_name = "BYTES", default_value_t = 0)]
    pub keep_content: usize,

    #[command(flatten)]
    pub route: RouteArgs,
}

/// The largest content the command makes: The whole of it is held in memory
/// and written to every reader.
const MAX_CONTENT_BYTES: usize = 64 * 1024 * 1024;

/// The marker the command offers when no text was given. It is different on
/// every run, so that a read of it is a read of this run's content.
fn marker(now_ns: u64, pid: u32) -> String {
    format!("dsido clipboard marker {now_ns:x}-{pid:x}")
}

/// The content to offer: The text, or the marker, repeated to the size asked
/// for when one was.
fn content_of(text: Option<&str>, size: Option<usize>, marker: &str) -> Result<Vec<u8>, String> {
    let base = text.unwrap_or(marker).as_bytes();
    let Some(size) = size else {
        return Ok(base.to_vec());
    };
    if size > MAX_CONTENT_BYTES {
        return Err(format!(
            "--size {size} is more than the {MAX_CONTENT_BYTES} bytes this command will hold"
        ));
    }
    if base.is_empty() {
        return Err("--size needs content to repeat, and the text is empty".to_owned());
    }
    Ok(base.iter().copied().cycle().take(size).collect())
}

fn mime_types_of(args: &ClipboardSetArgs) -> Vec<String> {
    if args.mime_types.is_empty() {
        TEXT_MIME_TYPES
            .iter()
            .map(|mime| (*mime).to_owned())
            .collect()
    } else {
        args.mime_types.clone()
    }
}

struct DataControlSetter {
    descriptor: Descriptor,
    protocol: &'static Protocol,
    plan: SetPlan,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for DataControlSetter {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let (protocol, plan) = (self.protocol, self.plan.clone());
        let window = Arc::clone(&self.window);
        tokio::task::spawn_blocking(move || {
            if protocol == &data_control::EXT {
                data_control::ext::set(&plan, &window)
            } else {
                data_control::wlr::set(&plan, &window)
            }
        })
        .await
        .map_err(|e| Fault::failed(format!("the clipboard task did not finish: {e}")))?
    }
}

/// The driver of one data-control protocol. It asks nobody and needs no
/// privilege, and it replaces what the clipboard holds.
fn data_control_setter(
    protocol: &'static Protocol,
    plan: SetPlan,
    window: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(DataControlSetter {
        descriptor: Descriptor {
            mechanism_id: protocol.set.0,
            function: "clipboard",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: protocol.set.1,
            gates: Gates {
                permission_dialog: false,
                needs_privilege: false,
                side_effects: true,
            },
        },
        protocol,
        plan,
        window,
    })
}

fn setter_of(
    way: Way,
    plan: SetPlan,
    args: &ClipboardSetArgs,
    bounds: &Bounds,
    json: bool,
) -> Result<Box<dyn Dissector>, Fault> {
    match way {
        Way::DataControl(protocol) => {
            let _ = (args, json);
            Ok(data_control_setter(
                protocol,
                plan,
                Arc::clone(&bounds.window),
            ))
        }
        Way::Portal if plan.which == Which::Primary => Err(Fault::not_available(
            "--primary does not apply to the portal route: The portal's Clipboard interface has \
             one selection, the clipboard",
        )),
        #[cfg(feature = "eis")]
        Way::Portal => Ok(crate::dissect::clipboard::portal_clipboard::setter_for(
            crate::dissect::clipboard::portal_clipboard::SetPlan {
                content: plan.content,
                mime_types: plan.mime_types,
                hold: plan.hold,
                keep_bytes: plan.keep_bytes,
            },
            args.route.dialog.wait(&bounds.person, json),
            Arc::clone(&bounds.window),
        )),
        #[cfg(not(feature = "eis"))]
        Way::Portal => Err(Fault::not_available(
            "this build has no portal clipboard route",
        )),
    }
}

#[derive(Debug, serde::Serialize)]
struct SetDocument {
    route: RouteTaken,
    #[serde(flatten)]
    set: summary::SetSummary,
}

/// `clipboard set`: Offer the content, hold it, write the capture, and say
/// how often it was asked for.
pub(crate) async fn run(
    args: &ClipboardSetArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let content = match content_of(
        args.text.as_deref(),
        args.size,
        &marker(timing::monotonic_now_ns(), std::process::id()),
    ) {
        Ok(content) => content,
        Err(why) => {
            clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
        }
    };
    let route = route::route_for(&args.route).await?;
    let plan = SetPlan {
        which: if args.primary {
            Which::Primary
        } else {
            Which::Selection
        },
        content,
        mime_types: mime_types_of(args),
        hold: Duration::from_secs(args.hold),
        keep_bytes: args.keep_content,
    };
    if !sink.json {
        println!("=== Clipboard, set ===");
        println!("Clipboard route: {} ({})", route.way.name(), route.why);
        println!(
            "Holding {} bytes as the {} for {} seconds. What was there is replaced and is not \
             put back.\n",
            plan.content.len(),
            plan.which.member(),
            args.hold
        );
    }
    let mut setter = setter_of(route.way, plan, args, bounds, sink.json)?;
    let budget = bounds.working_time();
    let taken = dissector::capture_within("dsido", setter.as_mut(), &budget).await;
    let document = SetDocument {
        route: RouteTaken::of(&route),
        set: summary::set_summary(&taken.capture.records),
    };
    if !sink.emit(&taken.capture.with_summary(&document))? {
        print!("{}", summary::set_text(&document.set));
        println!(
            "Pair this capture with a watcher's, with `dsitell clipboard <this capture> \
             <dsisee clipboard observe --read capture>`."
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

    #[test]
    fn the_marker_differs_from_run_to_run_and_names_the_tool() {
        let first = marker(0x1234, 77);
        assert_eq!(first, "dsido clipboard marker 1234-4d");
        assert_ne!(first, marker(0x1235, 77));
    }

    #[test]
    fn content_is_the_text_or_the_marker_repeated_to_the_size_asked_for() {
        assert_eq!(content_of(Some("hello"), None, "m").unwrap(), b"hello");
        assert_eq!(content_of(None, None, "marker").unwrap(), b"marker");
        assert_eq!(content_of(Some("ab"), Some(5), "m").unwrap(), b"ababa");
        assert_eq!(content_of(Some("abcdef"), Some(2), "m").unwrap(), b"ab");
        assert!(content_of(Some(""), Some(4), "m").is_err());
        assert!(
            content_of(None, Some(MAX_CONTENT_BYTES + 1), "m")
                .unwrap_err()
                .contains("--size")
        );
    }

    #[test]
    fn the_driver_declares_that_it_changes_the_clipboard() {
        let plan = SetPlan {
            which: Which::Selection,
            content: b"x".to_vec(),
            mime_types: vec!["text/plain".to_owned()],
            hold: Duration::ZERO,
            keep_bytes: 0,
        };
        for (protocol, id) in [
            (&data_control::EXT, "set-ext-data-control"),
            (&data_control::WLR, "set-wlr-data-control"),
        ] {
            let setter = data_control_setter(protocol, plan.clone(), Arc::default());
            let descriptor = setter.descriptor();
            assert_eq!(descriptor.mechanism_id, id);
            assert!(descriptor.gates.side_effects);
            assert!(!descriptor.gates.permission_dialog);
            assert_eq!(descriptor.function, "clipboard");
        }
    }
}
