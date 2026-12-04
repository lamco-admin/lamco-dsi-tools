//! The portal's input capture session: Input coming toward a program.
//!
//! One sequence: Reach the `InputCapture` portal, create a session (which in
//! version 1 of the interface is where the desktop asks a person, and from
//! version 2 is `Start`), read the zones, and set pointer barriers on them.
//! That much captures nothing: A barrier does nothing until the session is
//! enabled. Enabling is a separate call ([`enable`]), which only a caller
//! that may change the machine makes, and after it the pointer is taken from
//! the desktop when it crosses a barrier, until [`release`].

use std::num::NonZeroU32;
use std::os::fd::OwnedFd;

use ashpd::desktop::Session;
use ashpd::desktop::input_capture::{
    Barrier, Capabilities, ConnectToEISOptions, CreateSession2Options, CreateSessionOptions,
    DisableOptions, EnableOptions, GetZonesOptions, InputCapture, ReleaseOptions,
    SetPointerBarriersOptions, StartOptions,
};

use super::Fault;
use super::dbus::FoundService;
use super::portal_session::{
    DialogWait, Phase, Unopened, fault_of_portal, fault_of_reaching, person_decides,
    reach_frontend, timed,
};

const INTERFACE: &str = "org.freedesktop.portal.InputCapture";

/// `CreateSession2` and `Start` arrived in this version of the interface.
/// Before it, `CreateSession` is the call a person answers.
const START_SINCE: u32 = 2;

/// One zone: A rectangle of the desktop, as the portal gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Zone {
    pub width: u32,
    pub height: u32,
    pub x_offset: i32,
    pub y_offset: i32,
}

/// One barrier the instrument asked for: A line along an edge of a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BarrierAsked {
    pub id: u32,
    pub zone: usize,
    pub edge: &'static str,
    pub line: (i32, i32, i32, i32),
}

/// What `SetPointerBarriers` was sent and what it answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BarriersSet {
    pub zone_set: u32,
    pub asked: Vec<BarrierAsked>,
    /// The identifiers the portal answered as failed.
    pub failed: Vec<u32>,
}

/// An input capture session, with its zones read and its barriers set.
pub(crate) struct CaptureSession {
    pub proxy: InputCapture,
    /// The session, which stays open until [`close`] is called or the process
    /// leaves the bus. Dropping this value closes nothing.
    pub portal_session: Session<InputCapture>,
    /// The `version` property of the interface.
    pub version: u32,
    /// The `SupportedCapabilities` property, or why it was not read.
    pub supported: Result<u32, Fault>,
    /// The capabilities the instrument asked for, and those it was granted.
    pub requested: u32,
    pub granted: u32,
    pub zone_set: u32,
    pub zones: Vec<Zone>,
    /// Absent when there was no zone to put a barrier on.
    pub barriers: Option<BarriersSet>,
    pub frontend: FoundService,
    pub phases: Vec<Phase>,
}

/// A barrier along each of the four edges of every zone. An edge that two
/// zones share is not a place a barrier may be, and the portal says so by
/// answering that barrier as failed, which is recorded as its answer.
pub(crate) fn edge_barriers(zones: &[Zone]) -> Vec<BarrierAsked> {
    let mut asked = Vec::with_capacity(zones.len() * 4);
    for (zone, found) in zones.iter().enumerate() {
        let (left, top) = (found.x_offset, found.y_offset);
        let right = left.saturating_add_unsigned(found.width);
        let bottom = top.saturating_add_unsigned(found.height);
        for (edge, line) in [
            ("left", (left, top, left, bottom)),
            ("right", (right, top, right, bottom)),
            ("top", (left, top, right, top)),
            ("bottom", (left, bottom, right, bottom)),
        ] {
            asked.push(BarrierAsked {
                id: asked.len() as u32 + 1,
                zone,
                edge,
                line,
            });
        }
    }
    asked
}

/// Open an input capture session for `capabilities` (the portal's bits),
/// read its zones and set a barrier on every edge. A portal that is not
/// running is started first, as a step of its own.
pub(crate) async fn open(
    capabilities: u32,
    dialog: &DialogWait,
) -> Result<CaptureSession, Box<Unopened>> {
    let mut phases = Vec::with_capacity(7);
    let frontend = reach_frontend(&mut phases).await;
    let mut seen_version = None;
    let opened = open_reached(
        capabilities,
        dialog,
        &mut phases,
        &mut seen_version,
        frontend.clone(),
    )
    .await;
    opened.map_err(|fault| Unopened::after(frontend, phases, seen_version, fault))
}

/// The steps of [`open`] once the portal has been looked for. The steps and
/// the interface's version are written where the caller keeps them also when
/// a later step fails.
async fn open_reached(
    capabilities: u32,
    dialog: &DialogWait,
    phases: &mut Vec<Phase>,
    seen_version: &mut Option<u32>,
    frontend: FoundService,
) -> Result<CaptureSession, Fault> {
    let proxy = match timed(phases, "connect_portal", InputCapture::new()).await {
        Ok(proxy) => proxy,
        Err(e) => {
            return Err(fault_of_reaching(&e, INTERFACE, "reaching the InputCapture portal").await);
        }
    };
    let version = proxy.version();
    *seen_version = Some(version);
    let supported = proxy
        .supported_capabilities()
        .await
        .map(|supported| supported.bits())
        .map_err(|e| fault_of_portal(&e, "reading SupportedCapabilities"));
    let wanted = Capabilities::from_bits_retain(capabilities);

    let (portal_session, granted) = if version >= START_SINCE {
        let created = timed(
            phases,
            "create_session",
            proxy.create_session2(CreateSession2Options::default()),
        )
        .await;
        let session = match created {
            Ok(session) => session,
            Err(e) => {
                return Err(
                    fault_of_reaching(&e, INTERFACE, "creating the InputCapture session").await,
                );
            }
        };
        let started = person_decides(
            phases,
            dialog,
            "start",
            "starting the InputCapture session",
            async {
                proxy
                    .start(
                        &session,
                        None,
                        StartOptions::default().set_capabilities(wanted),
                    )
                    .await
                    .and_then(|request| request.response())
            },
        )
        .await;
        match started {
            Ok(response) => (session, response.capabilities().bits()),
            Err(fault) => {
                end_after(&session, &fault).await;
                return Err(fault);
            }
        }
    } else {
        // Version 1 has no `Start`: The dialog belongs to `CreateSession`.
        let (session, granted) = person_decides(
            phases,
            dialog,
            "create_session",
            "creating the InputCapture session",
            proxy.create_session(
                None,
                CreateSessionOptions::default().set_capabilities(wanted),
            ),
        )
        .await?;
        (session, granted.bits())
    };

    // From here on a session exists, and a step that fails would leave it
    // open. It is ended before the fault is handed on.
    match zones_and_barriers(&proxy, &portal_session, phases).await {
        Ok((zone_set, zones, barriers)) => Ok(CaptureSession {
            proxy,
            portal_session,
            version,
            supported,
            requested: capabilities,
            granted,
            zone_set,
            zones,
            barriers,
            frontend,
            phases: std::mem::take(phases),
        }),
        Err(fault) => {
            end_after(&portal_session, &fault).await;
            Err(fault)
        }
    }
}

async fn end_after(session: &Session<InputCapture>, fault: &Fault) {
    if let Err(unclosed) = close(session).await {
        tracing::warn!("{unclosed}, after: {fault}");
    }
}

async fn zones_and_barriers(
    proxy: &InputCapture,
    session: &Session<InputCapture>,
    phases: &mut Vec<Phase>,
) -> Result<(u32, Vec<Zone>, Option<BarriersSet>), Fault> {
    let read = timed(
        phases,
        "get_zones",
        proxy.zones(session, GetZonesOptions::default()),
    )
    .await
    .and_then(|request| request.response())
    .map_err(|e| fault_of_portal(&e, "calling GetZones"))?;
    let zone_set = read.zone_set();
    let zones: Vec<Zone> = read
        .regions()
        .iter()
        .map(|region| Zone {
            width: region.width(),
            height: region.height(),
            x_offset: region.x_offset(),
            y_offset: region.y_offset(),
        })
        .collect();
    if zones.is_empty() {
        return Ok((zone_set, zones, None));
    }

    let asked = edge_barriers(&zones);
    let sent: Vec<Barrier> = asked
        .iter()
        .filter_map(|barrier| Some(Barrier::new(NonZeroU32::new(barrier.id)?, barrier.line)))
        .collect();
    let answered = timed(
        phases,
        "set_pointer_barriers",
        proxy.set_pointer_barriers(
            session,
            &sent,
            zone_set,
            SetPointerBarriersOptions::default(),
        ),
    )
    .await
    .and_then(|request| request.response())
    .map_err(|e| fault_of_portal(&e, "calling SetPointerBarriers"))?;
    let failed = answered
        .failed_barriers()
        .iter()
        .map(|id| id.get())
        .collect();
    Ok((
        zone_set,
        zones,
        Some(BarriersSet {
            zone_set,
            asked,
            failed,
        }),
    ))
}

/// Take the libei socket of the session. The compositor sends captured input
/// through it once the session is enabled and a barrier is crossed.
pub(crate) async fn connect_to_eis(
    proxy: &InputCapture,
    session: &Session<InputCapture>,
) -> Result<OwnedFd, Fault> {
    proxy
        .connect_to_eis(session, ConnectToEISOptions::default())
        .await
        .map_err(|e| fault_of_portal(&e, "calling ConnectToEIS"))
}

/// Enable the session: From now on the pointer is taken from the desktop
/// when it crosses a barrier. This changes how the machine behaves.
pub(crate) async fn enable(
    proxy: &InputCapture,
    session: &Session<InputCapture>,
) -> Result<(), Fault> {
    proxy
        .enable(session, EnableOptions::default())
        .await
        .map_err(|e| fault_of_portal(&e, "calling Enable"))
}

/// Give captured input back to the desktop.
pub(crate) async fn release(
    proxy: &InputCapture,
    session: &Session<InputCapture>,
    activation_id: Option<u32>,
) -> Result<(), Fault> {
    proxy
        .release(
            session,
            ReleaseOptions::default().set_activation_id(activation_id),
        )
        .await
        .map_err(|e| fault_of_portal(&e, "calling Release"))
}

/// Disable the session, so that no barrier captures anything.
pub(crate) async fn disable(
    proxy: &InputCapture,
    session: &Session<InputCapture>,
) -> Result<(), Fault> {
    proxy
        .disable(session, DisableOptions::default())
        .await
        .map_err(|e| fault_of_portal(&e, "calling Disable"))
}

/// End the session: The `Close` method of the session object.
pub(crate) async fn close(session: &Session<InputCapture>) -> Result<(), Fault> {
    session
        .close()
        .await
        .map_err(|e| fault_of_portal(&e, "closing the InputCapture session"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_zone_gets_a_barrier_on_each_edge_with_an_identifier_of_its_own() {
        let zones = [
            Zone {
                width: 1920,
                height: 1080,
                x_offset: 0,
                y_offset: 0,
            },
            Zone {
                width: 2560,
                height: 1440,
                x_offset: 1920,
                y_offset: -200,
            },
        ];
        let asked = edge_barriers(&zones);
        assert_eq!(asked.len(), 8);
        let ids: Vec<u32> = asked.iter().map(|barrier| barrier.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8]);
        // The first zone's right edge runs from its top to its bottom.
        assert_eq!(
            (asked[1].zone, asked[1].edge, asked[1].line),
            (0, "right", (1920, 0, 1920, 1080))
        );
        assert_eq!(asked[2].line, (0, 0, 1920, 0));
        // The second zone starts above the first.
        assert_eq!(
            (asked[4].edge, asked[4].line),
            ("left", (1920, -200, 1920, 1240))
        );
        assert_eq!(asked[7].line, (1920, 1240, 4480, 1240));
        assert_eq!(edge_barriers(&[]), Vec::new());
    }
}
