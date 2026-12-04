//! The `clipboard observe` command, and which of the three routes a clipboard
//! command goes through.
//!
//! With no preference a command takes `ext-data-control-v1` when the
//! compositor advertises its manager, then `wlr-data-control`, and then the
//! portal's Clipboard interface, which shows a permission dialog and is
//! therefore taken only when dialogs were allowed. Which route was taken, and
//! why, is said in the output and written beside the capture.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;

use super::content::ContentLimits;
use super::data_control::{self, Protocol, WatchPlan};
use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::clipboard as summary;
use crate::record::Record;
use crate::transport::wayland::{self, Global};
use crate::transport::{Fault, FaultKind};

/// The portal route's name, for a person.
const PORTAL_ROUTE: &str = "the portal's Clipboard interface, on a RemoteDesktop session";
const CLIPBOARD_INTERFACE: &str = "org.freedesktop.portal.Clipboard";

/// Which route a command is to use.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RouteChoice {
    /// The route that is there: A data-control protocol the compositor advertises, or the portal with --allow-dialogs
    #[default]
    Auto,
    /// ext-data-control-v1
    ExtDataControl,
    /// wlr-data-control-unstable-v1
    WlrDataControl,
    /// The portal's Clipboard interface, which shows a permission dialog
    Portal,
}

/// What the clipboard commands share about their route.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct RouteArgs {
    /// The clipboard route to use
    #[arg(long, value_enum, default_value_t)]
    pub route: RouteChoice,

    /// Let --route auto take the portal route, which shows a permission dialog
    #[arg(long)]
    pub allow_dialogs: bool,

    #[cfg(feature = "eis")]
    #[command(flatten)]
    pub dialog: crate::cli::DialogArgs,
}

/// How a selection's content is read.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct ReadArgs {
    /// Read the content of each selection that is seen, and record its length and SHA-256
    #[arg(long)]
    pub read: bool,

    /// A mime type to read a selection as; may be given more than once, in order of preference (default: the text types)
    #[arg(long = "mime", value_name = "TYPE")]
    pub mime_types: Vec<String>,

    /// Stop a read at this many bytes
    #[arg(long, value_name = "BYTES", default_value_t = ContentLimits::DEFAULT_MAX_BYTES)]
    pub max_bytes: u64,

    /// Longest a source may take to deliver a selection's content, in seconds
    #[arg(long, value_name = "SECONDS", default_value_t = ContentLimits::DEFAULT_READ_TIMEOUT_SECS)]
    pub read_timeout: u64,

    /// Also store the first bytes of each content read in the capture (default: none; a clipboard can hold a password)
    #[arg(long, value_name = "BYTES", default_value_t = 0)]
    pub keep_content: usize,
}

impl ReadArgs {
    pub(crate) fn limits(&self) -> ContentLimits {
        ContentLimits {
            max_bytes: self.max_bytes,
            keep_bytes: self.keep_content,
            read_timeout: Duration::from_secs(self.read_timeout),
        }
    }
}

/// Arguments for `clipboard observe`.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct ClipboardObserveArgs {
    /// How long to go on recording changes of the selections, in seconds (0 records the present state)
    #[arg(short, long, default_value = "0")]
    pub duration: u64,

    #[command(flatten)]
    pub read: ReadArgs,

    #[command(flatten)]
    pub route: RouteArgs,
}

/// A way to reach the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    DataControl(&'static Protocol),
    Portal,
}

impl Way {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::DataControl(protocol) => protocol.name,
            Self::Portal => PORTAL_ROUTE,
        }
    }
}

/// The route a command goes through, and why that one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Route {
    pub way: Way,
    pub why: String,
}

/// What is known about the portal's Clipboard interface when a route is
/// picked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PortalOffer {
    Offered,
    NotOffered,
    /// It could not be found out, with why.
    Unknown(String),
    /// A data-control protocol was there, so the portal was not asked.
    NotAsked,
}

struct Offered<'a> {
    globals: &'a [Global],
    /// Why there are no globals to read, when the registry could not be.
    no_registry: Option<&'a str>,
    portal: PortalOffer,
}

/// Why a build cannot take the portal route.
const NO_PORTAL_ROUTE: &str = "this build has no portal clipboard route: It opens a RemoteDesktop \
                               session, which is the `eis` cargo feature";

/// Pick the route from what the session offers.
///
/// A route that was asked for by name is used whether or not it is offered:
/// Its dissector then reports what is missing, which is the answer to the
/// question that was asked.
fn choose_route(
    offered: &Offered<'_>,
    choice: RouteChoice,
    allow_dialogs: bool,
) -> Result<Route, Fault> {
    let advertised = |interface: &str| offered.globals.iter().any(|g| g.interface == interface);
    let (ext, wlr) = (
        advertised(data_control::EXT.manager),
        advertised(data_control::WLR.manager),
    );
    let asked = |way: Way| Route {
        way,
        why: "it was asked for with --route".to_owned(),
    };
    let portal_built = cfg!(feature = "eis");
    let no_protocol = offered.no_registry.map_or_else(
        || {
            format!(
                "the compositor advertises no data-control protocol: Neither {} nor {}",
                data_control::EXT.manager,
                data_control::WLR.manager
            )
        },
        |why| format!("no data-control protocol can be used ({why})"),
    );
    match choice {
        RouteChoice::ExtDataControl => Ok(asked(Way::DataControl(&data_control::EXT))),
        RouteChoice::WlrDataControl => Ok(asked(Way::DataControl(&data_control::WLR))),
        RouteChoice::Portal if portal_built => Ok(asked(Way::Portal)),
        RouteChoice::Portal => Err(Fault::not_available(NO_PORTAL_ROUTE)),
        RouteChoice::Auto if ext => Ok(Route {
            way: Way::DataControl(&data_control::EXT),
            why: if wlr {
                format!(
                    "the compositor advertises it; it advertises {} too, which --route \
                     wlr-data-control selects",
                    data_control::WLR.manager
                )
            } else {
                "the compositor advertises it, and no wlr-data-control".to_owned()
            },
        }),
        RouteChoice::Auto if wlr => Ok(Route {
            way: Way::DataControl(&data_control::WLR),
            why: format!(
                "the compositor advertises {}, and not {}",
                data_control::WLR.manager,
                data_control::EXT.manager
            ),
        }),
        RouteChoice::Auto => match &offered.portal {
            PortalOffer::Offered if !portal_built => Err(Fault::not_available(format!(
                "{no_protocol}. The portal exports Clipboard, which is the route here, and \
                 {NO_PORTAL_ROUTE}"
            ))),
            PortalOffer::Offered if allow_dialogs => Ok(Route {
                way: Way::Portal,
                why: format!(
                    "{no_protocol}, and the portal exports Clipboard; its permission dialog was \
                     allowed with --allow-dialogs"
                ),
            }),
            PortalOffer::Offered => Err(Fault::not_available(format!(
                "{no_protocol}. The portal exports Clipboard, which is the clipboard route here, \
                 and it shows a permission dialog: Pass --allow-dialogs to let this command open \
                 it, or name the route with --route portal"
            ))),
            PortalOffer::NotOffered => Err(Fault::not_available(format!(
                "{no_protocol}, and the portal exports no Clipboard interface"
            ))),
            PortalOffer::Unknown(why) => Err(Fault::not_available(format!(
                "{no_protocol}, and whether the portal exports Clipboard could not be read: {why}"
            ))),
            PortalOffer::NotAsked => Err(Fault::failed(
                "no data-control protocol is advertised and the portal was not asked".to_owned(),
            )),
        },
    }
}

/// Whether the portal exports Clipboard, from the interfaces its object
/// lists. No session is created, so no dialog appears, and a portal that is
/// not running is not started.
async fn read_portal_offer() -> Result<PortalOffer, Fault> {
    use crate::dissect::protocols::portal;
    use crate::transport::dbus::{self, Bus};
    let conn = dbus::connect(Bus::Session).await?;
    if dbus::name_owner(&conn, portal::PORTAL_NAME)
        .await?
        .is_none()
    {
        return Ok(PortalOffer::Unknown(
            "the portal is not running. It is started on demand, and this command does not \
             start it; `dsisee portal diagnose --wake-portal` does"
                .to_owned(),
        ));
    }
    let xml = dbus::introspection_xml(&conn, portal::PORTAL_NAME, portal::PORTAL_PATH).await?;
    let exported = portal::exported_interfaces(&xml);
    Ok(if exported.iter().any(|name| name == CLIPBOARD_INTERFACE) {
        PortalOffer::Offered
    } else {
        PortalOffer::NotOffered
    })
}

/// Read what the session offers and pick the route. The portal is asked only
/// when no data-control protocol is there.
pub(crate) async fn route_for(args: &RouteArgs) -> Result<Route, Fault> {
    if args.route != RouteChoice::Auto {
        let nothing = Offered {
            globals: &[],
            no_registry: None,
            portal: PortalOffer::NotAsked,
        };
        return choose_route(&nothing, args.route, args.allow_dialogs);
    }
    let read = tokio::task::spawn_blocking(wayland::enumerate_globals)
        .await
        .map_err(|e| Fault::failed(format!("the registry task did not finish: {e}")))?;
    let (globals, no_registry) = match read {
        Ok(globals) => (globals, None),
        Err(fault) if fault.kind == FaultKind::NotAvailable => (Vec::new(), Some(fault.message)),
        Err(fault) => return Err(fault),
    };
    let has_protocol = globals.iter().any(|g| {
        g.interface == data_control::EXT.manager || g.interface == data_control::WLR.manager
    });
    let portal = if has_protocol {
        PortalOffer::NotAsked
    } else {
        read_portal_offer()
            .await
            .unwrap_or_else(|fault| PortalOffer::Unknown(fault.message))
    };
    choose_route(
        &Offered {
            globals: &globals,
            no_registry: no_registry.as_deref(),
            portal,
        },
        args.route,
        args.allow_dialogs,
    )
}

struct DataControlDissector {
    descriptor: Descriptor,
    protocol: &'static Protocol,
    plan: WatchPlan,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for DataControlDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    /// The client blocks on the display socket, so it runs on a blocking
    /// task.
    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let (protocol, plan) = (self.protocol, self.plan.clone());
        let window = Arc::clone(&self.window);
        tokio::task::spawn_blocking(move || {
            if protocol == &data_control::EXT {
                data_control::ext::watch(&plan, &window)
            } else {
                data_control::wlr::watch(&plan, &window)
            }
        })
        .await
        .map_err(|e| Fault::failed(format!("the clipboard task did not finish: {e}")))?
    }
}

/// The watching dissector of one data-control protocol. It binds a manager
/// and reads what the compositor sends, and reads content only when the plan
/// says to, so it has no gate.
pub(crate) fn data_control_dissector(
    protocol: &'static Protocol,
    plan: WatchPlan,
    window: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(DataControlDissector {
        descriptor: Descriptor {
            mechanism_id: protocol.watch.0,
            function: "clipboard",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: protocol.watch.1,
            gates: Gates::NONE,
        },
        protocol,
        plan,
        window,
    })
}

/// The plan `observe` and `clipboard routes` run: The selections as they
/// are, and no content.
fn unattended() -> WatchPlan {
    WatchPlan {
        duration: Duration::ZERO,
        read: false,
        mime_types: Vec::new(),
        limits: ContentLimits {
            max_bytes: 0,
            keep_bytes: 0,
            read_timeout: Duration::ZERO,
        },
    }
}

/// The `ext-data-control` dissector as `observe` runs it.
pub(crate) fn ext_dissector() -> Box<dyn Dissector> {
    data_control_dissector(&data_control::EXT, unattended(), Arc::default())
}

/// The `wlr-data-control` dissector as `observe` runs it.
pub(crate) fn wlr_dissector() -> Box<dyn Dissector> {
    data_control_dissector(&data_control::WLR, unattended(), Arc::default())
}

/// The portal clipboard dissector as `observe` runs it: The session is
/// opened, whether the clipboard was enabled is recorded, and it is closed.
#[cfg(feature = "eis")]
pub(crate) fn portal_dissector(
    dialog: crate::transport::portal_session::DialogWait,
    window: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    let plan = unattended();
    super::portal_clipboard::dissector_for(
        super::portal_clipboard::WatchPlan {
            duration: plan.duration,
            read: plan.read,
            mime_types: plan.mime_types,
            limits: plan.limits,
        },
        dialog,
        window,
    )
}

/// The watching dissector of a route.
fn dissector_of(
    route: &Route,
    plan: WatchPlan,
    args: &RouteArgs,
    bounds: &Bounds,
    json: bool,
) -> Box<dyn Dissector> {
    match route.way {
        Way::DataControl(protocol) => {
            let _ = (args, json);
            data_control_dissector(protocol, plan, Arc::clone(&bounds.window))
        }
        #[cfg(feature = "eis")]
        Way::Portal => super::portal_clipboard::dissector_for(
            super::portal_clipboard::WatchPlan {
                duration: plan.duration,
                read: plan.read,
                mime_types: plan.mime_types,
                limits: plan.limits,
            },
            args.dialog.wait(&bounds.person, json),
            Arc::clone(&bounds.window),
        ),
        // `choose_route` gives no portal route in a build without it.
        #[cfg(not(feature = "eis"))]
        Way::Portal => {
            let _ = (args, json);
            data_control_dissector(&data_control::EXT, plan, Arc::clone(&bounds.window))
        }
    }
}

/// What the commands add to the capture about the choice they made.
#[derive(Debug, serde::Serialize)]
pub(crate) struct RouteTaken {
    route: &'static str,
    chosen_because: String,
}

impl RouteTaken {
    pub(crate) fn of(route: &Route) -> Self {
        Self {
            route: route.way.name(),
            chosen_because: route.why.clone(),
        }
    }
}

#[derive(Debug, serde::Serialize)]
struct ObserveSummary {
    route: RouteTaken,
    #[serde(flatten)]
    watched: summary::Watched,
}

/// `clipboard observe`: Record the selections through one route, and read
/// their content when asked to.
pub(crate) async fn run(
    tool: &'static str,
    args: &ClipboardObserveArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let route = route_for(&args.route).await?;
    if !sink.json {
        println!("=== Clipboard, recorded ===");
        println!("Clipboard route: {} ({})\n", route.way.name(), route.why);
    }
    let plan = WatchPlan {
        duration: Duration::from_secs(args.duration),
        read: args.read.read,
        mime_types: args.read.mime_types.clone(),
        limits: args.read.limits(),
    };
    let mut dissector = dissector_of(&route, plan, &args.route, bounds, sink.json);
    let budget = bounds.working_time();
    let taken = dissector::capture_within(tool, dissector.as_mut(), &budget)
        .await
        .or_fault()?;
    let document = ObserveSummary {
        route: RouteTaken::of(&route),
        watched: summary::watched(&taken.capture.records),
    };
    if !sink.emit(&taken.capture.with_summary(&document))? {
        print!("{}", summary::watched_text(&document.watched));
        if route.way == Way::Portal {
            println!(
                "The portal says when the selection changes and not what it is when the \
                 session starts, so a selection made before this command ran is not listed."
            );
        }
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn globals(interfaces: &[&str]) -> Vec<Global> {
        interfaces
            .iter()
            .enumerate()
            .map(|(index, interface)| Global {
                name: index as u32,
                interface: (*interface).to_owned(),
                version: 1,
            })
            .collect()
    }

    fn offered(globals: &[Global], portal: PortalOffer) -> Offered<'_> {
        Offered {
            globals,
            no_registry: None,
            portal,
        }
    }

    #[test]
    fn the_newer_protocol_is_taken_when_both_are_advertised_and_says_so() {
        let both = globals(&[
            "wl_seat",
            "zwlr_data_control_manager_v1",
            "ext_data_control_manager_v1",
        ]);
        let route = choose_route(
            &offered(&both, PortalOffer::NotAsked),
            RouteChoice::Auto,
            false,
        )
        .unwrap();
        assert_eq!(route.way, Way::DataControl(&data_control::EXT));
        assert!(
            route.why.contains("--route wlr-data-control"),
            "{}",
            route.why
        );

        let wlr_only = globals(&["wl_seat", "zwlr_data_control_manager_v1"]);
        let route = choose_route(
            &offered(&wlr_only, PortalOffer::NotAsked),
            RouteChoice::Auto,
            false,
        )
        .unwrap();
        assert_eq!(route.way, Way::DataControl(&data_control::WLR));
        assert_eq!(route.way.name(), "wlr-data-control-unstable-v1");
    }

    #[test]
    fn a_desktop_with_neither_protocol_goes_through_the_portal_only_when_allowed() {
        // GNOME: No data-control protocol, and the portal exports Clipboard.
        let gnome = globals(&["wl_seat", "wl_data_device_manager"]);
        let refused = choose_route(
            &offered(&gnome, PortalOffer::Offered),
            RouteChoice::Auto,
            false,
        )
        .unwrap_err();
        assert_eq!(refused.kind, FaultKind::NotAvailable);
        assert!(
            refused.message.contains("ext_data_control_manager_v1"),
            "{}",
            refused.message
        );
        let allowed = choose_route(
            &offered(&gnome, PortalOffer::Offered),
            RouteChoice::Auto,
            true,
        );
        if cfg!(feature = "eis") {
            assert!(
                refused.message.contains("--allow-dialogs"),
                "{}",
                refused.message
            );
            assert_eq!(allowed.unwrap().way, Way::Portal);
        } else {
            assert!(refused.message.contains("eis"), "{}", refused.message);
            assert!(allowed.is_err());
        }

        let nothing = choose_route(
            &offered(&gnome, PortalOffer::NotOffered),
            RouteChoice::Auto,
            true,
        )
        .unwrap_err();
        assert!(nothing.message.contains("no Clipboard interface"));
        let unknown = choose_route(
            &offered(
                &gnome,
                PortalOffer::Unknown("the portal is not running".to_owned()),
            ),
            RouteChoice::Auto,
            true,
        )
        .unwrap_err();
        assert!(unknown.message.contains("the portal is not running"));
    }

    #[test]
    fn a_route_asked_for_by_name_is_taken_without_a_look_at_the_session() {
        let nothing = offered(&[], PortalOffer::NotAsked);
        for (choice, way) in [
            (
                RouteChoice::ExtDataControl,
                Way::DataControl(&data_control::EXT),
            ),
            (
                RouteChoice::WlrDataControl,
                Way::DataControl(&data_control::WLR),
            ),
        ] {
            let route = choose_route(&nothing, choice, false).unwrap();
            assert_eq!(route.way, way);
            assert!(route.why.contains("--route"));
        }
        assert_eq!(
            choose_route(&nothing, RouteChoice::Portal, false).is_ok(),
            cfg!(feature = "eis")
        );
    }

    #[test]
    fn a_session_with_no_display_says_why_no_protocol_can_be_used() {
        let no_display = Offered {
            globals: &[],
            no_registry: Some("no Wayland display"),
            portal: PortalOffer::NotOffered,
        };
        let fault = choose_route(&no_display, RouteChoice::Auto, true).unwrap_err();
        assert!(
            fault.message.contains("no Wayland display"),
            "{}",
            fault.message
        );
    }

    #[test]
    fn the_data_control_dissectors_have_no_gate_and_read_no_content_unattended() {
        for (dissector, id) in [
            (ext_dissector(), "ext-data-control"),
            (wlr_dissector(), "wlr-data-control"),
        ] {
            let descriptor = dissector.descriptor();
            assert_eq!(descriptor.mechanism_id, id);
            assert_eq!(descriptor.function, "clipboard");
            assert_eq!(descriptor.gates, Gates::NONE);
        }
        assert!(!unattended().read);
    }
}
