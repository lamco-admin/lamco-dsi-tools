//! The health summary of each fixture capture, and a capture for every
//! finding in the catalog.

use std::collections::BTreeSet;

use super::*;
use crate::capture::{self, DissectorOutcome};
use crate::record::Kind;

const SWAY: &str = include_str!("../../../tests/fixtures/captures/wlroots-sway.json");
const GNOME: &str = include_str!("../../../tests/fixtures/captures/gnome.json");
const KDE: &str = include_str!("../../../tests/fixtures/captures/kde.json");
const NO_WAYLAND: &str = include_str!("../../../tests/fixtures/captures/no-wayland.json");
const NO_PORTAL: &str = include_str!("../../../tests/fixtures/captures/portal-not-running.json");
const FAILURES: &str = include_str!("../../../tests/fixtures/captures/dissector-failures.json");
const GNOME_CAST: &str = include_str!("../../../tests/fixtures/captures/gnome-screencast.json");
const KDE_CAST: &str = include_str!("../../../tests/fixtures/captures/kde-screencast.json");
const CAST_UNREAD: &str =
    include_str!("../../../tests/fixtures/captures/screencast-stream-unread.json");

const SWAY_STAGE5: &str =
    include_str!("../../../tests/fixtures/captures/sway-clipboard-outputs.json");
const GNOME_STAGE5: &str =
    include_str!("../../../tests/fixtures/captures/gnome-clipboard-outputs.json");
const CLIPBOARD_SET: &str =
    include_str!("../../../tests/fixtures/captures/sway-clipboard-set.json");
const OUTPUT_SET: &str = include_str!("../../../tests/fixtures/captures/sway-output-set.json");
const AUDIO_STREAM: &str = include_str!("../../../tests/fixtures/captures/sway-audio-stream.json");
const AUDIO_PLAY: &str = include_str!("../../../tests/fixtures/captures/sway-audio-play.json");
/// `KWin` 6.8.2 just after its session started, in the shape of a capture
/// taken on one on 2026-11-27: Nothing had called the portal. It is not in
/// [`FIXTURES`] because it holds the records of the draft interface's
/// dissector, which those are held to lack.
const KWIN_IDLE: &str = include_str!("../../../tests/fixtures/captures/kde-portal-idle.json");
const CAPTURE_MARKERS: &str =
    include_str!("../../../tests/fixtures/captures/sway-capture-markers.json");
const SCREEN_ANIMATE: &str =
    include_str!("../../../tests/fixtures/captures/sway-screen-animate.json");
/// A screen cast of linear DMA-BUFs the client library left unmapped, read
/// through the helper crate, with one buffer whose sync the driver refused.
const CAST_MARKERS: &str =
    include_str!("../../../tests/fixtures/captures/gnome-screencast-markers.json");

/// One GNOME session that asked for a virtual monitor on a remote desktop
/// session, twice: Through the dialog, and then with the restore token the
/// first run was given.
const VIRTUAL: &str = include_str!("../../../tests/fixtures/captures/gnome-virtual-monitor.json");
const VIRTUAL_RESTORED: &str =
    include_str!("../../../tests/fixtures/captures/gnome-virtual-monitor-restored.json");
const GNOME_OUTPUT_SET: &str =
    include_str!("../../../tests/fixtures/captures/gnome-output-set.json");
const KDE_OUTPUT_SET: &str = include_str!("../../../tests/fixtures/captures/kde-output-set.json");

/// Every fixture capture.
const FIXTURES: [&str; 19] = [
    SWAY,
    GNOME,
    KDE,
    NO_WAYLAND,
    NO_PORTAL,
    FAILURES,
    GNOME_CAST,
    KDE_CAST,
    CAST_UNREAD,
    SWAY_STAGE5,
    GNOME_STAGE5,
    CLIPBOARD_SET,
    OUTPUT_SET,
    AUDIO_STREAM,
    AUDIO_PLAY,
    VIRTUAL,
    VIRTUAL_RESTORED,
    GNOME_OUTPUT_SET,
    KDE_OUTPUT_SET,
];

fn load(text: &str) -> Capture {
    capture::parse(text, "fixture").unwrap()
}

fn states(summary: &HealthSummary) -> Vec<State> {
    summary.functions.iter().map(|f| f.state).collect()
}

fn ids(summary: &HealthSummary) -> Vec<&'static str> {
    summary.findings.iter().map(|f| f.id).collect()
}

fn function(summary: &HealthSummary, which: Function) -> &FunctionHealth {
    summary
        .functions
        .iter()
        .find(|f| f.function == which)
        .unwrap()
}

fn route<'a>(summary: &'a HealthSummary, which: Function, name: &str) -> &'a Route {
    function(summary, which)
        .routes
        .iter()
        .find(|r| r.id == name)
        .unwrap()
}

fn finding<'a>(summary: &'a HealthSummary, id: &str) -> &'a Finding {
    summary.findings.iter().find(|f| f.id == id).unwrap()
}

use State::{Absent, Assumed, Broken, NotExamined, Present, TriedFailed, Working};

// ── What a test changes in a fixture ────────────────────────────────────────

fn outcome_mut<'a>(capture: &'a mut Capture, mechanism: &str) -> &'a mut DissectorOutcome {
    capture
        .dissectors
        .iter_mut()
        .find(|d| d.mechanism_id == mechanism)
        .unwrap()
}

/// Make a dissector fall short, as if it had returned a fault and no records.
fn fall_short(capture: &mut Capture, mechanism: &str, status: OutcomeStatus, detail: &str) {
    capture.records.retain(|r| r.mechanism_id != mechanism);
    let outcome = outcome_mut(capture, mechanism);
    outcome.status = status;
    outcome.record_count = 0;
    outcome.detail = Some(detail.to_owned());
}

fn set_field(record: &mut Record, key: &str, value: Native) {
    let Native::Map(fields) = &mut record.payload else {
        panic!("the record's payload is not a map");
    };
    let field = fields.iter_mut().find(|(k, _)| k == key).unwrap();
    field.1 = value;
}

/// Records of one member, to change.
fn each_mut<'a>(
    capture: &'a mut Capture,
    mechanism: &'a str,
    member: &'a str,
) -> impl Iterator<Item = &'a mut Record> {
    capture
        .records
        .iter_mut()
        .filter(move |r| r.mechanism_id == mechanism && r.member == member)
}

fn gnome_without_the_libei_connection() -> Capture {
    let mut capture = load(GNOME);
    fall_short(
        &mut capture,
        "eis",
        OutcomeStatus::Skipped,
        "it shows a permission dialog; pass --allow-dialogs to run it",
    );
    capture
}

// ── The fixtures ────────────────────────────────────────────────────────────

#[test]
fn a_wlroots_desktop_captures_by_protocol_and_takes_input_by_virtual_devices() {
    let capture = load(SWAY);
    let summary = interpret(&capture);
    assert_eq!(
        states(&summary),
        [
            Working, Working, Present, Working, Present, Present, Working, Present
        ]
    );
    assert_eq!(ids(&summary), ["PORTAL-002", "PORTAL-005"]);

    // Capture is working because frames became ready, and the statement
    // points at those records and no others.
    let by_protocol = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_eq!(by_protocol.state, Working);
    let ready = by_protocol
        .statements
        .iter()
        .find(|s| s.text.contains("became ready"))
        .unwrap();
    assert_eq!(ready.records.len(), 3);
    assert!(
        ready
            .records
            .iter()
            .all(|i| capture.records[*i].member == "ready")
    );
    assert_eq!(
        route(&summary, Function::Capture, "screen_cast_portal").state,
        Present
    );
    // The compositor offers the older capture protocol too, and frames came
    // through it as well.
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Working
    );

    // The portal has no RemoteDesktop here. That route is absent, and input
    // is still present, because the virtual input protocols are advertised.
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Absent
    );
    assert_eq!(
        route(&summary, Function::Input, "wlr_virtual_input").state,
        Present
    );
    // The uinput node is there and the group the user is in may write it.
    let kernel = route(&summary, Function::Input, "kernel_uinput");
    assert_eq!(kernel.state, Present);
    assert!(kernel.has_dissector);
    assert!(
        kernel.statements[0]
            .text
            .contains("mode 0660, user 0 and group 995; by those bits user 1000 may open it"),
        "{}",
        kernel.statements[0].text
    );
    assert!(
        kernel.statements[0]
            .text
            .contains("access control lists were not read")
    );
    // Sway has no portal for it.
    assert_eq!(
        route(&summary, Function::Input, "input_capture_portal").state,
        Absent
    );

    assert_eq!(summary.overall.state, Some(Present));
    assert_eq!(
        (
            summary.overall.examined,
            summary.overall.not_examined,
            summary.overall.assumed
        ),
        (8, 0, 0)
    );
    assert!(!summary.fails(false) && !summary.fails(true));
}

#[test]
fn a_gnome_desktop_captures_through_the_portal_and_no_protocol_is_missed() {
    let summary = interpret(&load(GNOME));
    assert_eq!(
        states(&summary),
        [
            Working, Working, Working, Present, Working, Present, Present, Present
        ]
    );
    // The capture protocol is not advertised and nothing is raised for it.
    // That GNOME offers no data-control protocol is said, as an observation.
    assert_eq!(ids(&summary), ["CLIP-002"]);
    assert_eq!(finding(&summary, "CLIP-002").severity, Severity::Info);
    assert_eq!(
        route(&summary, Function::Capture, "ext_image_copy_capture").state,
        Absent
    );
    assert_eq!(
        route(&summary, Function::Capture, "screen_cast_portal").state,
        Present
    );
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Working
    );
    assert_eq!(
        route(&summary, Function::Input, "wlr_virtual_input").state,
        Absent
    );
}

#[test]
fn an_observed_connection_leaves_the_table_out() {
    let summary = interpret(&load(GNOME));
    let text = to_text(&summary);
    assert!(!text.contains("assumed from a built-in table"));
    assert!(text.contains("a RemoteDesktop session was created and started through it"));
}

#[test]
fn a_kde_desktop_has_both_portal_routes_and_the_table_is_labeled() {
    let capture = load(KDE);
    let summary = interpret(&capture);
    assert_eq!(
        states(&summary),
        [
            Working, Working, Present, Present, Present, Present, Working, Present
        ]
    );
    assert_eq!(ids(&summary), ["SES-002", "PORTAL-005"]);

    let locked = finding(&summary, "SES-002");
    assert_eq!(locked.records.len(), 1);
    assert!(matches!(
        capture.records[locked.records[0]].field("locked_hint"),
        Some(Native::Bool(true))
    ));

    // The route is present on the portal's record. The table's opinion about
    // KWin rides along, labeled, and decides nothing.
    let libei = route(&summary, Function::Input, "libei_portal");
    assert_eq!(libei.state, Present);
    let assumed = libei
        .statements
        .iter()
        .find(|s| s.text.contains(eis_assumption::LABEL))
        .unwrap();
    assert!(assumed.text.contains("for KWin, full"));
    assert!(assumed.text.contains("No basis for this entry was found"));
    assert_eq!(
        capture.records[assumed.records[0]].member,
        "compositor_version"
    );
}

#[test]
fn a_capture_taken_with_no_display_named_leaves_what_goes_through_wayland_not_examined() {
    // An X11 session: The session is absent, since logind lists it and it is
    // not Wayland. What goes through the Wayland display was not looked at,
    // because nothing named a display to the instrument, and that is said
    // as not examined and never as absent.
    let capture = load(NO_WAYLAND);
    let summary = interpret(&capture);
    assert_eq!(
        states(&summary),
        [
            Absent,
            NotExamined,
            Present,
            NotExamined,
            NotExamined,
            NotExamined,
            Present,
            NotExamined
        ]
    );
    // No route is called missing where the Wayland routes were not looked
    // for: CAP-001, INPUT-001 and CLIP-001 stay down.
    assert_eq!(
        ids(&summary),
        [
            "SES-001",
            "WL-001",
            "PORTAL-002",
            "PORTAL-004",
            "PORTAL-005"
        ]
    );
    let compositor = function(&summary, Function::CompositorAndProtocols);
    let why = compositor
        .statements
        .iter()
        .find(|s| {
            s.text
                .starts_with("not examined: WAYLAND_DISPLAY was not set")
        })
        .expect("the reason is stated");
    assert!(
        why.text
            .contains("was not set in the instrument's environment")
    );
    assert_eq!(
        capture.records[why.records[0]]
            .field("name")
            .and_then(Native::as_str),
        Some("WAYLAND_DISPLAY")
    );
    for (of, id) in [
        (Function::Capture, "ext_image_copy_capture"),
        (Function::Capture, "wlr_screencopy"),
        (Function::Outputs, "wl_output"),
    ] {
        let wayland = route(&summary, of, id);
        assert_eq!(wayland.state, NotExamined, "{id}");
        assert!(
            wayland.statements[0]
                .text
                .starts_with("not examined: WAYLAND_DISPLAY was not set in the instrument's"),
            "{id}: {}",
            wayland.statements[0].text
        );
    }
    assert_eq!(summary.overall.state, Some(Absent));
    // Absent is not a failure unless the caller says it is.
    assert!(!summary.fails(false));
    assert!(summary.fails(true));
}

/// A capture taken from a remote shell on a machine with a Wayland session:
/// The process is in a `tty` session and has no display variable, and logind
/// lists the user's Wayland session in the foreground. This is what
/// `dsisee observe` wrote on `KWin` 6.8.2 on 2026-11-27.
fn taken_over_a_remote_shell() -> Capture {
    let mut capture = load(NO_WAYLAND);
    let kind = each_mut(&mut capture, "compositor-identity", "environment_variable")
        .find(|r| r.field("name").and_then(Native::as_str) == Some("XDG_SESSION_TYPE"))
        .unwrap();
    set_field(kind, "value", Native::Str("tty".to_owned()));
    for session in each_mut(&mut capture, "logind", "session_state") {
        set_field(session, "type", Native::Str("wayland".to_owned()));
    }
    capture
}

#[test]
fn a_capture_taken_over_a_remote_shell_claims_nothing_about_the_desktop_it_did_not_ask() {
    let capture = taken_over_a_remote_shell();
    let summary = interpret(&capture);
    // The session is what logind lists, whatever session the instrument's
    // own process was in.
    let session = function(&summary, Function::Session);
    assert_eq!(session.state, Working);
    assert!(session.statements.iter().any(|s| {
        s.text
            .contains("the instrument's own process was in a `tty` session")
    }));
    for of in [
        Function::CompositorAndProtocols,
        Function::Capture,
        Function::Clipboard,
        Function::Outputs,
    ] {
        assert_eq!(function(&summary, of).state, NotExamined, "{of:?}");
    }
    assert!(ids(&summary).contains(&"WL-001"));
    assert!(ids(&summary).contains(&"SES-001"));
}

#[test]
fn a_portal_that_is_not_running_leaves_the_protocol_routes_standing() {
    let capture = load(NO_PORTAL);
    let summary = interpret(&capture);
    assert_eq!(
        states(&summary),
        [
            Working, Working, Absent, Working, Present, Present, Present, Present
        ]
    );
    assert_eq!(ids(&summary), ["ENV-001", "PORTAL-001"]);
    // As on Sway 1.9: no ext-image-copy-capture, and capture is working
    // because frames became ready through wlr-screencopy. The statement
    // points at that dissector's ready records and no others.
    assert_eq!(
        route(&summary, Function::Capture, "ext_image_copy_capture").state,
        Absent
    );
    let screencopy = route(&summary, Function::Capture, "wlr_screencopy");
    assert_eq!(screencopy.state, Working);
    let ready = screencopy
        .statements
        .iter()
        .find(|s| s.text.contains("3 of 3 requested frames became ready"))
        .unwrap();
    assert_eq!(ready.records.len(), 3);
    assert!(ready.records.iter().all(|i| {
        capture.records[*i].member == "ready"
            && capture.records[*i].mechanism_id == "wlr-screencopy"
    }));
    assert_eq!(
        route(&summary, Function::Capture, "screen_cast_portal").state,
        Absent
    );

    let frontend = finding(&summary, "PORTAL-001");
    assert_eq!(capture.records[frontend.records[0]].member, "frontend");
    let version = finding(&summary, "ENV-001");
    assert!(
        version
            .statement
            .contains("`labwc --version` gave no answer")
    );
}

#[test]
fn a_dissector_that_failed_or_timed_out_leaves_its_function_not_examined() {
    let summary = interpret(&load(FAILURES));
    assert_eq!(
        states(&summary),
        [
            Working,
            Working,
            NotExamined,
            NotExamined,
            NotExamined,
            NotExamined,
            NotExamined,
            Present
        ]
    );
    assert_eq!(ids(&summary), ["PW-001", "CLIP-002"]);

    let portal = function(&summary, Function::Portal);
    assert!(
        portal.statements[0]
            .text
            .contains("the `portal` dissector timed out")
    );
    assert_eq!(portal.statements[0].dissectors, ["portal"]);

    // Two capture routes were looked at and are absent. The third was not
    // looked at, so capture is not called absent.
    assert_eq!(
        route(&summary, Function::Capture, "ext_image_copy_capture").state,
        Absent
    );
    assert_eq!(
        route(&summary, Function::Capture, "screen_cast_portal").state,
        NotExamined
    );

    // The table's Mutter entry is withdrawn, so nothing is assumed for input
    // and nothing from the table is stated.
    let libei = route(&summary, Function::Input, "libei_portal");
    assert_eq!(libei.state, NotExamined);
    assert!(
        !libei
            .statements
            .iter()
            .any(|s| s.text.contains(eis_assumption::LABEL))
    );

    // What was not examined is counted apart and is not the overall state.
    // The outputs are advertised by the registry and nothing read them, so
    // they are present, which is the worst of what was examined.
    assert_eq!(summary.overall.state, Some(Present));
    assert_eq!(
        (
            summary.overall.examined,
            summary.overall.not_examined,
            summary.overall.assumed
        ),
        (3, 5, 0)
    );
    assert!(!summary.fails(true));

    let pipewire = finding(&summary, "PW-001");
    assert_eq!(pipewire.dissectors, ["pipewire-graph"]);
    assert!(pipewire.statement.contains("Host is down"));
}

/// The failures fixture as it would read on `KWin`, the one compositor the
/// table still has an entry for.
fn failures_on_kwin() -> Capture {
    let mut capture = load(FAILURES);
    for version in each_mut(&mut capture, "compositor-identity", "compositor_version") {
        set_field(version, "compositor", Native::Str("KWin".to_owned()));
    }
    capture
}

#[test]
fn input_with_nothing_under_it_but_the_table_is_assumed_and_says_so() {
    let summary = interpret(&failures_on_kwin());
    let libei = route(&summary, Function::Input, "libei_portal");
    assert_eq!(libei.state, Assumed);
    assert!(
        libei
            .statements
            .iter()
            .any(|s| s.text.contains(eis_assumption::LABEL) && s.text.contains("for KWin"))
    );
    assert_eq!(function(&summary, Function::Input).state, Assumed);
    assert_eq!(
        (
            summary.overall.examined,
            summary.overall.not_examined,
            summary.overall.assumed
        ),
        (3, 4, 1)
    );
}

// ── Every statement has something under it ──────────────────────────────────

#[test]
fn every_statement_and_finding_points_into_the_capture() {
    for text in FIXTURES {
        let capture = load(text);
        let summary = interpret(&capture);
        let statements = summary.functions.iter().flat_map(|f| {
            f.statements
                .iter()
                .chain(f.routes.iter().flat_map(|r| &r.statements))
        });
        for statement in statements {
            assert!(
                statement.records.iter().all(|i| *i < capture.records.len()),
                "{}",
                statement.text
            );
            for dissector in &statement.dissectors {
                assert!(capture.dissector(dissector).is_some(), "{}", statement.text);
            }
            // Only a statement about the toolkit itself rests on nothing: that
            // it has no dissector for something, or that the capture, being
            // one command's, does not list one.
            if statement.records.is_empty() && statement.dissectors.is_empty() {
                assert!(
                    statement.text.contains("no dissector")
                        || statement.text.contains("the capture lists no `"),
                    "{}",
                    statement.text
                );
            }
        }
        for finding in &summary.findings {
            assert!(
                !finding.records.is_empty()
                    || !finding.dissectors.is_empty()
                    || !finding.header.is_empty(),
                "{}",
                finding.id
            );
        }
    }
}

#[test]
fn a_function_with_a_state_other_than_not_examined_rests_on_a_record() {
    for text in FIXTURES {
        let summary = interpret(&load(text));
        for function in &summary.functions {
            if function.state == NotExamined {
                continue;
            }
            let on_records = function
                .statements
                .iter()
                .chain(function.routes.iter().flat_map(|r| &r.statements))
                .any(|s| !s.records.is_empty());
            assert!(on_records, "{}", function.name);
        }
    }
}

// ── A capture for each finding the fixtures do not raise ────────────────────

fn without_a_boot_identifier() -> Capture {
    let mut capture = load(SWAY);
    capture.clock.boot_id = None;
    capture
}

fn with_no_session_in_the_foreground() -> Capture {
    let mut capture = load(SWAY);
    for session in each_mut(&mut capture, "logind", "session_state") {
        set_field(session, "active", Native::Bool(false));
    }
    capture
}

fn with_session_properties_that_were_not_read(properties: &[&str]) -> Capture {
    let mut capture = load(SWAY);
    for session in each_mut(&mut capture, "logind", "session_state") {
        if session.field("class").and_then(Native::as_str) != Some("user") {
            continue;
        }
        for property in properties {
            set_field(
                session,
                property,
                Native::not_read("refused: reading it: access denied"),
            );
        }
    }
    capture
}

#[test]
fn a_session_whose_foreground_state_was_not_read_is_not_called_inactive() {
    let capture = with_session_properties_that_were_not_read(&["active", "locked_hint"]);
    let summary = interpret(&capture);
    // Not read is not false: nothing says the session is in the background,
    // so SES-003 is not raised, and the session is present and not working.
    assert!(!ids(&summary).contains(&"SES-003"));
    assert!(!ids(&summary).contains(&"SES-002"));
    assert_eq!(function(&summary, Function::Session).state, Present);

    let unread = finding(&summary, "SES-004");
    assert!(unread.statement.contains("active of session 2"));
    assert!(unread.statement.contains("locked_hint of session 2"));
    assert_eq!(unread.records.len(), 1);
    assert_eq!(capture.records[unread.records[0]].member, "session_state");

    let session = function(&summary, Function::Session);
    assert!(session.statements.iter().any(|s| {
        s.text
            .contains("whether it is in the foreground was not read")
            && s.text.contains("whether it is locked was not read")
    }));
}

#[test]
fn a_session_whose_type_was_not_read_is_not_counted_as_anything() {
    let summary = interpret(&with_session_properties_that_were_not_read(&["type"]));
    assert!(ids(&summary).contains(&"SES-004"));
    // It may be the graphical session, so neither "none is listed" nor "none
    // is active" is said.
    assert!(!ids(&summary).contains(&"SES-003"));
    let session = function(&summary, Function::Session);
    assert!(
        !session
            .statements
            .iter()
            .any(|s| s.text.contains("lists no graphical session"))
    );
}

/// The fixture whose portal is not running, as it reads when dsisee was told
/// to wake it: the state as found, the request, then the state afterwards.
fn with_a_portal_the_instrument_woke(started: bool) -> Capture {
    let mut capture = load(NO_PORTAL);
    let found = capture
        .records
        .iter()
        .position(|r| r.mechanism_id == "portal" && r.member == "frontend")
        .unwrap();
    let asked_ns = capture.records[found].instrument_arrival_ns + 1_000;
    let answered_ns = asked_ns + 412_500_000;
    let stamp = |role: &str, value_ns: u64| crate::timing::Stamp {
        clock: crate::timing::ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    };
    let mut request = Record::observed_at(
        ("portal", "protocols.portal"),
        "frontend_activation",
        Kind::Op {
            initiative: crate::record::Initiative::ProtocolPush,
        },
        Native::Map(vec![(
            "result".to_owned(),
            if started {
                Native::Str("started".to_owned())
            } else {
                Native::not_read("not available: not provided by any .service files")
            },
        )]),
        answered_ns,
    );
    request.stamps = vec![stamp("requested", asked_ns), stamp("answered", answered_ns)];
    let mut after = capture.records[found].clone();
    after.instrument_arrival_ns = answered_ns + 1_000;
    if started {
        set_field(&mut after, "has_owner", Native::Bool(true));
        set_field(&mut after, "owner", Native::Str(":1.77".to_owned()));
    }
    capture.records.insert(found + 1, request);
    capture.records.insert(found + 2, after);
    outcome_mut(&mut capture, "portal").record_count += 2;
    capture
}

#[test]
fn a_portal_the_instrument_woke_is_never_shown_as_found_running() {
    let capture = with_a_portal_the_instrument_woke(true);
    let summary = interpret(&capture);
    // The later frontend record decides the state, and the first statement
    // says who started the portal and how long it took.
    assert!(!ids(&summary).contains(&"PORTAL-001"));
    let portal = function(&summary, Function::Portal);
    let woken = &portal.statements[0];
    assert!(
        woken.text.contains("the instrument woke it"),
        "{}",
        woken.text
    );
    assert!(woken.text.contains("--wake-portal"));
    assert!(woken.text.contains("after 412.5 ms"), "{}", woken.text);
    assert_eq!(woken.records.len(), 2);
    assert_eq!(capture.records[woken.records[0]].member, "frontend");
    assert!(matches!(
        capture.records[woken.records[0]].field("has_owner"),
        Some(Native::Bool(false))
    ));
    assert_eq!(
        capture.records[woken.records[1]].member,
        "frontend_activation"
    );
    assert!(to_text(&summary).contains("the instrument woke it"));
}

#[test]
fn a_portal_that_would_not_start_is_still_absent_and_says_what_was_tried() {
    let summary = interpret(&with_a_portal_the_instrument_woke(false));
    assert_eq!(function(&summary, Function::Portal).state, Absent);
    assert!(ids(&summary).contains(&"PORTAL-001"));
    let portal = function(&summary, Function::Portal);
    assert!(portal.statements[0].text.contains("that failed"));
    assert!(portal.statements[0].text.contains(".service files"));
    assert!(portal.statements[1].text.contains("still has no owner"));
}

#[test]
fn a_portal_nothing_would_start_is_a_problem_and_says_what_the_bus_listed() {
    let summary = interpret(&load(NO_PORTAL));
    assert_eq!(function(&summary, Function::Portal).state, Absent);
    let stopped = finding(&summary, "PORTAL-001");
    assert_eq!(stopped.severity, Severity::Problem);
    assert!(
        stopped
            .statement
            .contains("does not list it among the names it can start"),
        "{}",
        stopped.statement
    );
    assert!(!ids(&summary).contains(&"PORTAL-008"));
    // Each route through it is absent on the same record.
    for (of, id) in PORTAL_ROUTES {
        let through = route(&summary, of, id);
        assert_eq!(through.state, Absent, "{id}");
        assert!(
            through.statements.iter().any(|s| s
                .text
                .contains("D-Bus does not list its name among those it can start")),
            "{id}"
        );
    }
}

/// The routes that go through the portal, each with its function.
const PORTAL_ROUTES: [(Function, &str); 4] = [
    (Function::Capture, "screen_cast_portal"),
    (Function::Input, "libei_portal"),
    (Function::Input, "input_capture_portal"),
    (Function::Clipboard, "portal_clipboard"),
];

const IDLE_REASON: &str =
    "not running; D-Bus can start it on demand; `--wake-portal` has dsisee do so";

#[test]
fn a_portal_the_bus_can_start_is_not_examined_and_never_absent() {
    let capture = load(KWIN_IDLE);
    let summary = interpret(&capture);
    assert_eq!(
        states(&summary),
        [
            Working,
            Working,
            NotExamined,
            NotExamined,
            NotExamined,
            Working,
            Present,
            Working
        ]
    );
    // The overall line is the worst of what was examined, and nothing that
    // was examined is absent.
    assert_eq!(summary.overall.state, Some(Present));
    assert_eq!(summary.overall.not_examined, 3);
    assert!(!summary.fails(true));

    let portal = function(&summary, Function::Portal);
    assert!(portal.statements[0].text.contains(IDLE_REASON));
    let frontend = portal.statements[0].records[0];
    assert_eq!(capture.records[frontend].member, "frontend");
    assert!(matches!(
        capture.records[frontend].field("activatable"),
        Some(Native::Bool(true))
    ));

    for (of, id) in PORTAL_ROUTES {
        let through = route(&summary, of, id);
        assert_eq!(through.state, NotExamined, "{id}");
        let why = through
            .statements
            .iter()
            .find(|s| s.text.contains(IDLE_REASON))
            .unwrap_or_else(|| panic!("{id} does not say why"));
        assert_eq!(why.records, [frontend], "{id}");
    }
    // Nothing is assumed of a libei connection where no portal was running
    // to open one through.
    assert!(!to_text(&summary).contains(eis_assumption::LABEL));

    // One statement of level info, and none of the findings that say a
    // function has no route.
    assert_eq!(ids(&summary), ["PORTAL-008"]);
    let idle = finding(&summary, "PORTAL-008");
    assert_eq!(idle.severity, Severity::Info);
    assert!(idle.statement.contains("normally started on demand"));
    assert!(idle.statement.contains("--wake-portal"));
    assert!(idle.explanation.contains("started on demand"));
    assert!(idle.action.unwrap().contains("--wake-portal"));
}

/// The idle portal's capture as a build wrote it that recorded only that the
/// name had no owner, or one in which listing the activatable names failed.
fn with_an_unowned_portal_of_unknown_standing(activatable: Option<Native>) -> Capture {
    let mut capture = load(KWIN_IDLE);
    let frontend = each_mut(&mut capture, "portal", "frontend").next().unwrap();
    let Native::Map(fields) = &mut frontend.payload else {
        panic!("the record's payload is not a map");
    };
    fields.retain(|(key, _)| key != "activatable");
    if let Some(value) = activatable {
        fields.push(("activatable".to_owned(), value));
    }
    capture
}

#[test]
fn a_portal_whose_standing_is_not_known_is_not_examined_and_raises_nothing() {
    for (unknown, reason) in [
        (None, "the capture does not hold it"),
        (
            Some(Native::not_read(
                "failed: listing the activatable bus names",
            )),
            "failed: listing the activatable bus names",
        ),
    ] {
        let summary = interpret(&with_an_unowned_portal_of_unknown_standing(unknown));
        let portal = function(&summary, Function::Portal);
        assert_eq!(portal.state, NotExamined);
        assert!(
            portal.statements[0].text.contains(reason),
            "{}",
            portal.statements[0].text
        );
        assert!(ids(&summary).is_empty(), "{:?}", ids(&summary));
        for (of, id) in PORTAL_ROUTES {
            assert_eq!(route(&summary, of, id).state, NotExamined, "{id}");
        }
    }
}

#[test]
fn an_idle_portal_that_a_session_then_started_is_read_from_the_session() {
    // The portal dissector found the name unowned; a later dissector that
    // has to call the portal had D-Bus start it. Its own records decide its
    // route, and the portal function still says how it was found.
    let mut capture = with_a_portal_a_session_started();
    let frontend = capture
        .records
        .iter()
        .position(|r| r.mechanism_id == "portal" && r.member == "frontend")
        .unwrap();
    capture.records[frontend].payload = Native::Map(vec![
        (
            "bus_name".to_owned(),
            Native::Str("org.freedesktop.portal.Desktop".to_owned()),
        ),
        ("has_owner".to_owned(), Native::Bool(false)),
        ("owner".to_owned(), Native::Null),
        ("activatable".to_owned(), Native::Bool(true)),
    ]);
    let summary = interpret(&capture);
    assert_eq!(function(&summary, Function::Portal).state, NotExamined);
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Working
    );
    assert!(ids(&summary).contains(&"PORTAL-007"));
    assert!(ids(&summary).contains(&"PORTAL-008"));
    assert!(!ids(&summary).contains(&"PORTAL-001"));
}

/// The GNOME fixture as it reads when the libei dissector found the portal
/// not running and had D-Bus start it before its first call.
fn with_a_portal_a_session_started() -> Capture {
    let mut capture = load(GNOME);
    let found = each_mut(&mut capture, "eis", "frontend_before")
        .next()
        .unwrap();
    let looked_ns = found.instrument_arrival_ns;
    let stamp = |role: &str, value_ns: u64| crate::timing::Stamp {
        clock: crate::timing::ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    };
    found.payload = Native::Map(vec![
        ("had_owner".to_owned(), Native::Bool(false)),
        ("start_requested".to_owned(), Native::Bool(true)),
        ("result".to_owned(), Native::Str("started".to_owned())),
    ]);
    found.stamps = vec![
        stamp("observed", looked_ns),
        stamp("requested", looked_ns + 100),
        stamp("answered", looked_ns + 100 + 388_200_000),
    ];
    capture
}

#[test]
fn a_portal_a_session_dissector_started_is_said_to_be_the_instruments_doing() {
    let capture = with_a_portal_a_session_started();
    let summary = interpret(&capture);
    let started = finding(&summary, "PORTAL-007");
    assert_eq!(started.severity, findings::Severity::Info);
    assert!(
        started
            .statement
            .contains("was not running before the `eis` dissector's first call"),
        "{}",
        started.statement
    );
    assert!(
        started
            .statement
            .contains("D-Bus answered `started` after 388.2 ms")
    );
    assert_eq!(started.records.len(), 1);
    assert_eq!(
        capture.records[started.records[0]].member,
        "frontend_before"
    );
    let portal = function(&summary, Function::Portal);
    assert!(
        portal
            .statements
            .iter()
            .any(|s| s.text.contains("asked D-Bus to start it"))
    );

    // A portal that was found running raises nothing.
    assert!(!ids(&interpret(&load(GNOME))).contains(&"PORTAL-007"));
}

/// Make a dissector read as one the command's time limit ended.
fn cut_short(capture: &mut Capture, mechanism: &str, started: bool) {
    fall_short(
        capture,
        mechanism,
        OutcomeStatus::TimedOut,
        if started {
            "cut off while it was running: the command's working time limit of 5 seconds \
             (--timeout) ran out"
        } else {
            "not started: the command's working time limit of 5 seconds (--timeout) ran out \
             before its turn"
        },
    );
    let outcome = outcome_mut(capture, mechanism);
    outcome.cut_short_by = Some(capture::CutShortBy::CommandTimeLimit);
    if !started {
        outcome.took = None;
    }
}

#[test]
fn a_dissector_the_command_limit_cut_short_is_not_a_failure_of_the_desktop() {
    let mut capture = load(SWAY);
    cut_short(&mut capture, "wayland-registry", true);
    cut_short(&mut capture, "pipewire-graph", false);
    cut_short(&mut capture, "ext-image-copy", false);
    let summary = interpret(&capture);

    // A registry, a graph or a capture session that timed out by itself
    // raises WL-002, PW-001 or CAP-002. One the command ran out of time for
    // raises nothing: Nothing was learned about the desktop.
    for id in ["WL-002", "PW-001", "CAP-002", "CAP-001"] {
        assert!(!ids(&summary).contains(&id), "{id}");
    }
    let compositor = function(&summary, Function::CompositorAndProtocols);
    assert_ne!(compositor.state, Broken);
    assert!(compositor.statements.iter().any(|s| {
        s.text
            .contains("the `wayland-registry` dissector did not finish")
            && s.text.contains("--timeout")
            && s.dissectors == ["wayland-registry"]
    }));
    assert_ne!(function(&summary, Function::Capture).state, Broken);
    assert!(!summary.fails(true));
}

fn with_a_display_that_did_not_answer() -> Capture {
    let mut capture = load(SWAY);
    fall_short(
        &mut capture,
        "wayland-registry",
        OutcomeStatus::Failed,
        "connecting to the Wayland display: Connection refused",
    );
    capture
}

fn with_a_display_variable_and_no_socket() -> Capture {
    let mut capture = load(NO_WAYLAND);
    let variable = each_mut(&mut capture, "compositor-identity", "environment_variable")
        .find(|r| r.field("name").and_then(Native::as_str) == Some("WAYLAND_DISPLAY"))
        .unwrap();
    set_field(variable, "value", Native::Str("wayland-0".to_owned()));
    capture
}

fn with_an_old_remote_desktop() -> Capture {
    let mut capture = gnome_without_the_libei_connection();
    let interface = each_mut(&mut capture, "portal", "interface")
        .find(|r| r.field("interface").and_then(Native::as_str) == Some(REMOTE_DESKTOP))
        .unwrap();
    set_field(interface, "version", Native::U32(1));
    capture
}

fn with_a_frontend_that_did_not_describe_itself() -> Capture {
    let mut capture = gnome_without_the_libei_connection();
    capture.records.retain(|r| {
        r.mechanism_id != "portal" || !matches!(r.member.as_str(), "interface" | "properties")
    });
    capture.records.push(Record::observed_at(
        ("portal", "protocols.portal"),
        "interfaces",
        Kind::Snapshot,
        Native::not_read("timed out: introspecting the portal object: no reply"),
        1,
    ));
    capture
}

fn with_xruns() -> Capture {
    let mut capture = load(SWAY);
    let driver = each_mut(&mut capture, "pipewire-profiler", "profiler.driver")
        .last()
        .unwrap();
    set_field(driver, "xrun_count", Native::U64(3));
    capture
}

fn with_a_malformed_dump() -> Capture {
    let mut capture = load(SWAY);
    let at = capture
        .records
        .iter()
        .position(|r| r.mechanism_id == "pipewire-graph")
        .unwrap();
    let arrival_ns = capture.records[at].instrument_arrival_ns;
    capture.records.insert(
        at + 1,
        Record::observed_at(
            ("pipewire-graph", "capture.pipewire_graph"),
            "dump_malformed",
            Kind::Snapshot,
            Native::Map(vec![
                (
                    "parse_error".to_owned(),
                    Native::Str("key must be a string at line 2866 column 9".to_owned()),
                ),
                (
                    "skipped".to_owned(),
                    Native::List(vec![Native::Map(vec![
                        ("line".to_owned(), Native::U64(2866)),
                        ("object_id".to_owned(), Native::U64(71)),
                        ("text".to_owned(), Native::Str("[ ]".to_owned())),
                    ])]),
                ),
            ]),
            arrival_ns,
        ),
    );
    outcome_mut(&mut capture, "pipewire-graph").record_count += 1;
    capture
}

#[test]
fn a_malformed_dump_is_a_notice_and_the_graph_still_counts() {
    let capture = with_a_malformed_dump();
    let summary = interpret(&capture);
    let malformed = finding(&summary, "PW-003");
    assert!(malformed.statement.contains("1 value(s) with no key"));
    assert_eq!(
        capture.records[malformed.records[0]].member,
        "dump_malformed"
    );
    // The rest of the graph was read, so the route stands as it did.
    assert_eq!(
        route(&summary, Function::Capture, "screen_cast_portal").state,
        Present
    );
    assert!(!ids(&summary).contains(&"PW-001"));
}

fn with_frames_that_all_failed() -> Capture {
    let mut capture = load(SWAY);
    for ready in each_mut(&mut capture, "ext-image-copy", "ready") {
        ready.member = "failed".to_owned();
        ready.payload = Native::Map(vec![(
            "reason".to_owned(),
            Native::Str("BufferConstraints".to_owned()),
        )]);
    }
    capture
}

/// Frames asked for through wlr-screencopy that were still waiting when the
/// window ended: no ready event and no failed one.
fn with_screencopy_frames_that_never_came() -> Capture {
    let mut capture = load(NO_PORTAL);
    capture
        .records
        .retain(|r| r.mechanism_id != "wlr-screencopy" || r.member != "ready");
    capture
}

#[test]
fn screencopy_frames_that_never_came_break_capture_and_have_their_own_finding() {
    let capture = with_screencopy_frames_that_never_came();
    let summary = interpret(&capture);
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Broken
    );
    assert_eq!(function(&summary, Function::Capture).state, Broken);
    let none = finding(&summary, "CAP-003");
    assert!(none.statement.contains("3 frames were requested"));
    assert!(
        none.records
            .iter()
            .all(|i| capture.records[*i].member == "capture_output")
    );
    // The other protocol's finding is not raised for it.
    assert!(!ids(&summary).contains(&"CAP-002"));
}

#[test]
fn a_screencopy_dissector_that_failed_breaks_its_route() {
    let mut capture = load(NO_PORTAL);
    fall_short(
        &mut capture,
        "wlr-screencopy",
        OutcomeStatus::Failed,
        "the compositor described no shared-memory buffer for the frame",
    );
    let summary = interpret(&capture);
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Broken
    );
    assert_eq!(finding(&summary, "CAP-003").dissectors, ["wlr-screencopy"]);
}

#[test]
fn a_registry_with_the_screencopy_global_and_no_run_is_present_and_not_working() {
    // What `dsisee wayland protocols --out` shows: the global, and no frames.
    let mut capture = load(NO_PORTAL);
    capture
        .records
        .retain(|r| r.mechanism_id != "wlr-screencopy");
    capture
        .dissectors
        .retain(|d| d.mechanism_id != "wlr-screencopy");
    let summary = interpret(&capture);
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Present
    );
}

// ── The portal route: A ScreenCast session and its PipeWire stream ──────────

const CAST: &str = "portal-screencast";
const CAST_ROUTE: &str = "screen_cast_portal";

#[test]
fn a_screen_cast_whose_buffers_arrived_makes_the_portal_route_work() {
    let capture = load(GNOME_CAST);
    let summary = interpret(&capture);
    let by_portal = route(&summary, Function::Capture, CAST_ROUTE);
    assert_eq!(by_portal.state, Working);
    assert_eq!(function(&summary, Function::Capture).state, Working);
    // No capture protocol is advertised, and that is still no fault.
    assert_eq!(
        route(&summary, Function::Capture, "ext_image_copy_capture").state,
        Absent
    );
    assert!(!ids(&summary).iter().any(|id| id.starts_with("CAP-")));

    let arrived = by_portal
        .statements
        .iter()
        .find(|s| s.text.contains("buffers arrived"))
        .unwrap();
    assert_eq!(
        arrived.text,
        "6 buffers arrived from node 87 (100 % DMA-BUF, 0 % memory)"
    );
    assert_eq!(arrived.records.len(), 6);
    assert!(
        arrived
            .records
            .iter()
            .all(|i| capture.records[*i].member == "buffer")
    );
    let session = by_portal
        .statements
        .iter()
        .find(|s| s.text.contains("answered with 1 stream(s)"))
        .unwrap();
    let members: Vec<&str> = session
        .records
        .iter()
        .map(|i| capture.records[*i].member.as_str())
        .collect();
    assert_eq!(members, ["portal_start", "stream"]);

    // Opening the session exercised the portal itself.
    let portal = function(&summary, Function::Portal);
    assert_eq!(portal.state, Working);
    assert!(
        portal
            .statements
            .iter()
            .any(|s| s.text == "a ScreenCast session was created and started through it")
    );
    // The libei dialog was declined in this capture, which breaks nothing.
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Present
    );
}

#[test]
fn memory_buffers_work_as_well_as_dma_bufs_and_are_counted_apart() {
    let summary = interpret(&load(KDE_CAST));
    let by_portal = route(&summary, Function::Capture, CAST_ROUTE);
    assert_eq!(by_portal.state, Working);
    assert!(
        by_portal
            .statements
            .iter()
            .any(|s| s.text == "5 buffers arrived from node 64 (0 % DMA-BUF, 100 % memory)")
    );
    assert!(!ids(&summary).iter().any(|id| id.starts_with("CAP-")));
}

#[test]
fn a_stream_that_was_not_read_leaves_the_route_present_and_says_so() {
    let capture = load(CAST_UNREAD);
    let summary = interpret(&capture);
    let by_portal = route(&summary, Function::Capture, CAST_ROUTE);
    // The portal half was exercised. Nothing says the PipeWire half works,
    // and nothing says it is broken.
    assert_eq!(by_portal.state, Present);
    assert_eq!(function(&summary, Function::Capture).state, Present);
    assert_eq!(ids(&summary), ["CAP-006"]);

    let unread = finding(&summary, "CAP-006");
    assert_eq!(unread.severity, Severity::Notice);
    assert!(unread.statement.contains("the stream was not read"));
    assert!(unread.statement.contains("no PipeWire client"));
    assert_eq!(unread.records.len(), 1);
    assert_eq!(capture.records[unread.records[0]].member, "pipewire_stream");
    assert!(!summary.fails(true));
}

fn with_a_screen_cast_that_delivered_no_buffer() -> Capture {
    let mut capture = load(GNOME_CAST);
    capture
        .records
        .retain(|r| r.mechanism_id != CAST || r.member != "buffer");
    capture
}

#[test]
fn a_screen_cast_that_delivered_no_buffer_breaks_capture_with_the_states_it_went_through() {
    let capture = with_a_screen_cast_that_delivered_no_buffer();
    let summary = interpret(&capture);
    assert_eq!(route(&summary, Function::Capture, CAST_ROUTE).state, Broken);
    assert_eq!(function(&summary, Function::Capture).state, Broken);

    let none = finding(&summary, "CAP-004");
    assert_eq!(
        none.statement,
        "no buffer arrived from the stream (its states: connecting, paused, streaming)"
    );
    let members: BTreeSet<&str> = none
        .records
        .iter()
        .map(|i| capture.records[*i].member.as_str())
        .collect();
    assert_eq!(members, BTreeSet::from(["state_changed", "stream_connect"]));
    assert_eq!(none.dissectors, [CAST]);
    // It is not the finding for a stream nobody read.
    assert!(!ids(&summary).contains(&"CAP-006"));
}

#[test]
fn a_stream_that_ended_in_an_error_says_what_pipewire_said() {
    let mut capture = with_a_screen_cast_that_delivered_no_buffer();
    let last = each_mut(&mut capture, CAST, "state_changed")
        .last()
        .unwrap();
    last.payload = Native::Map(vec![
        ("old".to_owned(), Native::Str("paused".to_owned())),
        ("new".to_owned(), Native::Str("error".to_owned())),
        (
            "error".to_owned(),
            Native::Str("no more input formats".to_owned()),
        ),
    ]);
    let summary = interpret(&capture);
    assert_eq!(
        finding(&summary, "CAP-004").statement,
        "no buffer arrived from the stream (its states: connecting, paused, error; its error: no \
         more input formats)"
    );
}

fn with_a_screen_cast_that_could_not_be_opened() -> Capture {
    let mut capture = load(GNOME_CAST);
    fall_short(
        &mut capture,
        CAST,
        OutcomeStatus::Failed,
        "selecting the sources: Invalid cursor mode 4",
    );
    capture
}

#[test]
fn a_screen_cast_that_could_not_be_opened_is_broken() {
    let summary = interpret(&with_a_screen_cast_that_could_not_be_opened());
    assert_eq!(route(&summary, Function::Capture, CAST_ROUTE).state, Broken);
    let failed = finding(&summary, "CAP-005");
    assert_eq!(failed.dissectors, [CAST]);
    assert!(failed.statement.contains("Invalid cursor mode 4"));
}

#[test]
fn a_session_that_started_with_no_stream_is_broken_too() {
    let mut capture = load(CAST_UNREAD);
    capture
        .records
        .retain(|r| r.member != "stream" && r.member != "pipewire_stream");
    let summary = interpret(&capture);
    assert_eq!(route(&summary, Function::Capture, CAST_ROUTE).state, Broken);
    let empty = finding(&summary, "CAP-005");
    assert!(empty.statement.contains("its answer listed no stream"));
    assert_eq!(capture.records[empty.records[0]].member, "portal_start");
}

#[test]
fn a_start_recorded_as_listing_no_stream_raises_the_same_finding_on_its_records() {
    // What the dissector hands back since it stopped calling
    // OpenPipeWireRemote for a session with no stream: The steps up to
    // Start, the answer as a record, and an outcome of failed.
    let mut capture = load(CAST_UNREAD);
    capture.records.retain(|r| {
        !matches!(
            r.member.as_str(),
            "stream" | "pipewire_stream" | "portal_open_pipewire_remote" | "pipewire_remote"
        )
    });
    capture.records.push(Record::observed_at(
        (CAST, "capture.portal_screencast"),
        cast_timing::NO_STREAM_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("streams".to_owned(), Native::U64(0)),
            (
                "pipewire_remote".to_owned(),
                Native::not_read("OpenPipeWireRemote was not called"),
            ),
        ]),
        9_000_000_000,
    ));
    let outcome = outcome_mut(&mut capture, CAST);
    outcome.status = OutcomeStatus::Failed;
    outcome.detail = Some("the portal answered Start as a success with no stream".to_owned());
    let summary = interpret(&capture);
    assert_eq!(route(&summary, Function::Capture, CAST_ROUTE).state, Broken);
    let empty = finding(&summary, "CAP-005");
    assert!(empty.statement.contains("its answer listed no stream"));
    assert!(empty.statement.contains("no PipeWire remote was asked for"));
    let members: Vec<&str> = empty
        .records
        .iter()
        .map(|index| capture.records[*index].member.as_str())
        .collect();
    assert_eq!(members, ["portal_start", cast_timing::NO_STREAM_MEMBER]);
}

#[test]
fn a_declined_or_unanswered_screen_cast_dialog_is_not_a_failure_of_the_desktop() {
    for (status, detail) in [
        (
            OutcomeStatus::Refused,
            "starting the ScreenCast session: the request was cancelled",
        ),
        (
            OutcomeStatus::TimedOut,
            "the permission dialog was not answered within 120 seconds",
        ),
    ] {
        let mut capture = load(GNOME_CAST);
        fall_short(&mut capture, CAST, status, detail);
        let summary = interpret(&capture);
        let by_portal = route(&summary, Function::Capture, CAST_ROUTE);
        // The portal still shows the route is there. Nobody let it be exercised.
        assert_eq!(by_portal.state, Present, "{detail}");
        assert!(by_portal.statements.iter().any(|s| s.text.contains(detail)));
        assert!(!ids(&summary).iter().any(|id| id.starts_with("CAP-")));
    }
}

#[test]
fn a_screen_cast_that_was_skipped_leaves_the_route_as_the_portal_shows_it() {
    // A default run: The dialog gate is closed.
    let summary = interpret(&load(KDE));
    let by_portal = route(&summary, Function::Capture, CAST_ROUTE);
    assert_eq!(by_portal.state, Present);
    assert!(
        by_portal
            .statements
            .iter()
            .any(|s| s.text.contains("`portal-screencast` dissector was skipped"))
    );
    // A capture from before the dissector existed lists none and says nothing
    // about it.
    let older = interpret(&load(GNOME));
    let by_portal = route(&older, Function::Capture, CAST_ROUTE);
    assert_eq!(by_portal.state, Present);
    assert!(
        !by_portal
            .statements
            .iter()
            .any(|s| s.text.contains("portal-screencast"))
    );
}

#[test]
fn a_screen_cast_the_command_limit_cut_short_is_not_examined_as_a_failure() {
    let mut capture = load(GNOME_CAST);
    cut_short(&mut capture, CAST, true);
    let summary = interpret(&capture);
    assert_eq!(
        route(&summary, Function::Capture, CAST_ROUTE).state,
        Present
    );
    assert!(!ids(&summary).iter().any(|id| id.starts_with("CAP-")));
}

fn with_a_connection_that_closed() -> Capture {
    let mut capture = load(GNOME);
    let after = capture.records.last().unwrap().instrument_arrival_ns + 1;
    capture.records.push(Record::observed_at(
        ("eis", "input.eis"),
        "stream_closed",
        Kind::Event,
        Native::Map(vec![(
            "how".to_owned(),
            Native::Str("end_of_stream".to_owned()),
        )]),
        after,
    ));
    capture
}

fn with_no_device_resumed() -> Capture {
    let mut capture = load(GNOME);
    capture
        .records
        .retain(|r| r.mechanism_id != "eis" || r.member != "device_resumed");
    capture
}

/// A connection that stayed open and was given nothing: No seat, and so no
/// device.
fn with_no_seat_announced() -> Capture {
    let mut capture = load(GNOME);
    capture.records.retain(|r| {
        r.mechanism_id != "eis"
            || !matches!(
                r.member.as_str(),
                "seat_added" | "seat_bound" | "device_added" | "device_resumed"
            )
    });
    capture
}

fn with_a_connection_that_could_not_be_opened() -> Capture {
    let mut capture = load(GNOME);
    fall_short(
        &mut capture,
        "eis",
        OutcomeStatus::Failed,
        "the libei handshake: unexpected end of stream",
    );
    capture
}

#[test]
fn a_capture_without_a_boot_identifier_says_its_clock_is_not_named() {
    let summary = interpret(&without_a_boot_identifier());
    let clock = finding(&summary, "ENV-002");
    assert_eq!(clock.header, ["clock.boot_id"]);
    assert!(clock.statement.contains("clock.boot_id"));
}

#[test]
fn no_session_in_the_foreground_is_a_finding_and_the_session_is_only_present() {
    let summary = interpret(&with_no_session_in_the_foreground());
    assert!(ids(&summary).contains(&"SES-003"));
    assert_eq!(function(&summary, Function::Session).state, Present);
}

#[test]
fn a_display_that_does_not_answer_is_broken() {
    let summary = interpret(&with_a_display_that_did_not_answer());
    assert_eq!(
        function(&summary, Function::CompositorAndProtocols).state,
        Broken
    );
    let display = finding(&summary, "WL-002");
    assert_eq!(display.dissectors, ["wayland-registry"]);
    assert!(display.statement.contains("Connection refused"));
    // With no registry, a protocol route was not looked at. It is not absent.
    assert_eq!(
        route(&summary, Function::Input, "wlr_virtual_input").state,
        NotExamined
    );
    assert!(summary.fails(false));
}

#[test]
fn a_display_variable_that_names_no_socket_is_told_from_no_display_at_all() {
    let summary = interpret(&with_a_display_variable_and_no_socket());
    assert!(ids(&summary).contains(&"WL-003"));
    assert!(!ids(&summary).contains(&"WL-001"));
    assert_eq!(
        function(&summary, Function::CompositorAndProtocols).state,
        Absent
    );
}

#[test]
fn a_remote_desktop_below_version_two_has_no_libei_route() {
    let summary = interpret(&with_an_old_remote_desktop());
    assert!(ids(&summary).contains(&"PORTAL-003"));
    assert!(!ids(&summary).contains(&"PORTAL-002"));
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Absent
    );
    // GNOME has no other input route with a dissector, so input is absent.
    assert_eq!(function(&summary, Function::Input).state, Absent);
    assert!(ids(&summary).contains(&"INPUT-001"));
}

#[test]
fn a_frontend_that_does_not_describe_itself_is_broken_and_its_routes_unknown() {
    let summary = interpret(&with_a_frontend_that_did_not_describe_itself());
    assert_eq!(function(&summary, Function::Portal).state, Broken);
    assert!(ids(&summary).contains(&"PORTAL-006"));
    // Not knowing the interfaces is not the same as their being absent.
    assert!(!ids(&summary).contains(&"PORTAL-002"));
    assert_eq!(
        route(&summary, Function::Capture, "screen_cast_portal").state,
        NotExamined
    );
    assert_eq!(function(&summary, Function::Capture).state, NotExamined);
}

#[test]
fn xruns_are_reported_with_the_records_that_count_them() {
    let capture = with_xruns();
    let summary = interpret(&capture);
    let xruns = finding(&summary, "PW-002");
    assert!(xruns.statement.contains('3'));
    assert_eq!(capture.records[xruns.records[0]].member, "profiler.driver");
    // The count changes no state.
    assert_eq!(function(&summary, Function::Capture).state, Working);
}

#[test]
fn frames_that_all_failed_break_capture_even_with_another_route_present() {
    let summary = interpret(&with_frames_that_all_failed());
    assert_eq!(
        route(&summary, Function::Capture, "ext_image_copy_capture").state,
        Broken
    );
    assert_eq!(
        route(&summary, Function::Capture, "screen_cast_portal").state,
        Present
    );
    assert_eq!(function(&summary, Function::Capture).state, Broken);
    assert!(ids(&summary).contains(&"CAP-002"));
    assert_eq!(summary.overall.state, Some(Broken));
    assert!(summary.fails(false));
}

#[test]
fn a_libei_connection_that_closed_is_broken_and_names_no_cause() {
    let summary = interpret(&with_a_connection_that_closed());
    assert_eq!(function(&summary, Function::Input).state, Broken);
    let closed = finding(&summary, "INPUT-002");
    assert!(closed.statement.contains("stream_closed: end_of_stream"));
    assert!(closed.explanation.contains("No cause is named"));
}

#[test]
fn a_portal_session_that_closed_is_reported_with_how_it_was_seen() {
    let mut capture = with_a_connection_that_closed();
    let closed = each_mut(&mut capture, "eis", "stream_closed")
        .next()
        .unwrap();
    closed.payload = Native::Map(vec![
        (
            "how".to_owned(),
            Native::Str("portal_session_closed".to_owned()),
        ),
        ("detail".to_owned(), Native::Str("{}".to_owned())),
    ]);
    let summary = interpret(&capture);
    assert!(
        finding(&summary, "INPUT-002")
            .statement
            .contains("stream_closed: portal_session_closed")
    );
}

#[test]
fn a_connection_with_no_device_resumed_is_present_and_not_working() {
    let summary = interpret(&with_no_device_resumed());
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Present
    );
    assert!(ids(&summary).contains(&"INPUT-003"));
}

#[test]
fn an_open_connection_with_no_seat_and_one_with_no_resume_are_said_apart() {
    let said = |capture: &Capture| {
        let summary = interpret(capture);
        let libei = route(&summary, Function::Input, "libei_portal");
        assert_eq!(libei.state, Present);
        let finding = finding(&summary, "INPUT-003");
        // The finding says what the route's statement says.
        assert_eq!(finding.statement, libei.statements[0].text);
        assert_ne!(finding.records.len(), 0);
        finding.statement.clone()
    };

    let no_seat = said(&with_no_seat_announced());
    assert!(
        no_seat.contains("stayed open, and the compositor announced no seat in the 5.0 s it was watched after the handshake"),
        "{no_seat}"
    );
    assert!(!no_seat.contains("resumed"), "{no_seat}");

    let no_resume = said(&with_no_device_resumed());
    assert!(
        no_resume.contains("a seat was announced 1.8 ms after the handshake"),
        "{no_resume}"
    );
    assert!(
        no_resume.contains("2 device(s) were announced, the first 2.8 ms after the handshake; none was resumed, in the 5.0 s"),
        "{no_resume}"
    );
    assert_ne!(no_seat, no_resume);

    // Closed is a third thing, with a finding of its own.
    let closed = interpret(&with_a_connection_that_closed());
    assert!(!ids(&closed).contains(&"INPUT-003"));
    let statement = &finding(&closed, "INPUT-002").statement;
    assert!(
        statement.contains("the libei connection closed"),
        "{statement}"
    );
    assert!(
        statement.contains("before it closed, a seat was announced 1.8 ms after the handshake"),
        "{statement}"
    );

    // A connection that works says when each of the three came.
    let working = interpret(&load(GNOME));
    let libei = route(&working, Function::Input, "libei_portal");
    assert_eq!(libei.state, Working);
    assert!(
        libei.statements[0]
            .text
            .contains("2 resumed, the first 4.1 ms after the handshake"),
        "{}",
        libei.statements[0].text
    );
    let explanation = finding(&interpret(&with_no_seat_announced()), "INPUT-003").explanation;
    assert!(explanation.contains("no seat at all"));
}

#[test]
fn a_connection_that_could_not_be_opened_is_broken() {
    let summary = interpret(&with_a_connection_that_could_not_be_opened());
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Broken
    );
    assert!(
        finding(&summary, "INPUT-004")
            .statement
            .contains("handshake")
    );
}

#[test]
fn a_declined_dialog_is_not_a_failure_of_the_desktop() {
    let mut capture = load(GNOME);
    fall_short(
        &mut capture,
        "eis",
        OutcomeStatus::Refused,
        "starting the RemoteDesktop session: the request was cancelled",
    );
    let summary = interpret(&capture);
    // The portal still shows the route is there. Nobody let it be exercised.
    assert_eq!(
        route(&summary, Function::Input, "libei_portal").state,
        Present
    );
    assert!(!ids(&summary).iter().any(|id| id.starts_with("INPUT-")));
}

// ── Input, driven: What `dsido` and the input capture session recorded ─────

/// One more outcome in a capture, as an injector or a session dissector
/// leaves it, with its records.
fn with_outcome(
    mut capture: Capture,
    mechanism: &str,
    status: OutcomeStatus,
    detail: Option<&str>,
    records: Vec<Record>,
) -> Capture {
    let mut outcome = capture.dissectors[0].clone();
    outcome.mechanism_id = mechanism.to_owned();
    outcome.function = "input".to_owned();
    outcome.status = status;
    outcome.record_count = records.len();
    outcome.detail = detail.map(str::to_owned);
    outcome.cut_short_by = None;
    capture.dissectors.push(outcome);
    capture.records.extend(records);
    capture
}

/// A capture that holds one injector and nothing else, as `dsido` writes it.
fn injected(
    mechanism: &str,
    status: OutcomeStatus,
    detail: Option<&str>,
    records: Vec<Record>,
) -> Capture {
    let mut capture = load(SWAY);
    capture.tool = "dsido".to_owned();
    capture.records.clear();
    let template = capture.dissectors[0].clone();
    capture.dissectors = vec![template];
    let mut capture = with_outcome(capture, mechanism, status, detail, records);
    capture.dissectors.remove(0);
    capture
}

fn drive_record(mechanism: &'static str, member: &str, fields: Vec<(String, Native)>) -> Record {
    Record::observed_at(
        (mechanism, "input.inject"),
        member,
        Kind::Op {
            initiative: crate::record::Initiative::ProtocolPush,
        },
        Native::Map(fields),
        1_000,
    )
}

/// An action and two key steps, as every route records them.
fn typed(mechanism: &'static str, skipped: &str) -> Vec<Record> {
    vec![
        drive_record(
            mechanism,
            "action",
            vec![
                ("action".to_owned(), Native::Str("text".to_owned())),
                ("typed".to_owned(), Native::Str("a".to_owned())),
                ("skipped".to_owned(), Native::Str(skipped.to_owned())),
            ],
        ),
        drive_record(mechanism, "key", vec![("seq".to_owned(), Native::U64(0))]),
        drive_record(mechanism, "key", vec![("seq".to_owned(), Native::U64(1))]),
    ]
}

#[test]
fn steps_sent_through_a_route_make_it_and_the_function_working() {
    for (mechanism, route_id) in [
        ("inject-eis", "libei_portal"),
        ("inject-wlr", "wlr_virtual_input"),
        ("inject-kernel", "kernel_uinput"),
    ] {
        let capture = injected(mechanism, OutcomeStatus::Ran, None, typed(mechanism, ""));
        let summary = interpret(&capture);
        let driven = route(&summary, Function::Input, route_id);
        assert_eq!(driven.state, Working, "{route_id}");
        let sent = driven
            .statements
            .iter()
            .find(|s| s.text.contains("steps of a `text` action were sent"))
            .unwrap_or_else(|| panic!("{route_id}: {:?}", driven.statements));
        assert!(sent.text.starts_with("2 steps"), "{}", sent.text);
        // The statement rests on the two steps and nothing else.
        assert_eq!(sent.records.len(), 2);
        assert!(
            sent.records
                .iter()
                .all(|i| capture.records[*i].member == "key")
        );
        assert!(sent.text.contains("is not in this capture"));
        assert_eq!(function(&summary, Function::Input).state, Working);
        assert!(!ids(&summary).iter().any(|id| id.starts_with("INPUT-")));
    }
}

fn with_a_text_that_lost_a_character() -> Capture {
    injected(
        "inject-wlr",
        OutcomeStatus::Ran,
        None,
        typed("inject-wlr", "é"),
    )
}

#[test]
fn a_character_with_no_key_is_a_finding_on_the_action_record() {
    let capture = with_a_text_that_lost_a_character();
    let summary = interpret(&capture);
    let lost = finding(&summary, "INPUT-007");
    assert!(lost.statement.contains("\"é\""), "{}", lost.statement);
    assert_eq!(capture.records[lost.records[0]].member, "action");
}

fn with_an_injector_that_failed() -> Capture {
    injected(
        "inject-wlr",
        OutcomeStatus::Failed,
        Some("sending the steps: The compositor raised protocol error 1"),
        Vec::new(),
    )
}

fn with_an_injector_that_was_refused() -> Capture {
    injected(
        "inject-kernel",
        OutcomeStatus::Refused,
        Some("user 1000 may not open /dev/uinput for writing"),
        Vec::new(),
    )
}

#[test]
fn an_injector_is_called_an_injector_and_a_dissector_a_dissector() {
    // The last live run read "the `inject-kernel` dissector was refused".
    for capture in [
        with_an_injector_that_failed(),
        with_an_injector_that_was_refused(),
    ] {
        let said = to_text(&interpret(&capture));
        for route in ["inject-eis", "inject-wlr", "inject-kernel"] {
            assert!(!said.contains(&format!("`{route}` dissector")), "{said}");
        }
        assert!(!said.contains("dissector outcome: inject-"), "{said}");
        assert!(said.contains("injector outcome: inject-"), "{said}");
    }
    let refused = to_text(&interpret(&with_an_injector_that_was_refused()));
    assert!(
        refused.contains("the `inject-kernel` injector was refused"),
        "{refused}"
    );
    // A dissector keeps its word.
    let observed = to_text(&interpret(&with_a_display_that_did_not_answer()));
    assert!(observed.contains("` dissector"), "{observed}");
    assert!(!observed.contains("injector outcome"), "{observed}");
}

#[test]
fn an_injector_that_failed_breaks_its_route_and_one_that_was_refused_does_not() {
    let failed = interpret(&with_an_injector_that_failed());
    assert_eq!(
        route(&failed, Function::Input, "wlr_virtual_input").state,
        Broken
    );
    assert_eq!(function(&failed, Function::Input).state, Broken);
    assert!(
        finding(&failed, "INPUT-005")
            .statement
            .contains("protocol error")
    );

    // A refusal is the route saying no: It is there, and it is not broken.
    let refused = interpret(&with_an_injector_that_was_refused());
    assert_eq!(
        route(&refused, Function::Input, "kernel_uinput").state,
        Present
    );
    assert!(
        finding(&refused, "INPUT-006")
            .statement
            .contains("may not open /dev/uinput")
    );
    assert!(!ids(&refused).contains(&"INPUT-005"));
    assert_ne!(function(&refused, Function::Input).state, Broken);

    // A declined dialog on the libei route is a person's answer.
    let declined = interpret(&injected(
        "inject-eis",
        OutcomeStatus::Refused,
        Some("starting the RemoteDesktop session: the request was cancelled"),
        Vec::new(),
    ));
    assert!(!ids(&declined).iter().any(|id| id.starts_with("INPUT-")));

    // A route that is not there is absent, and nothing is wrong with it.
    let missing = interpret(&injected(
        "inject-wlr",
        OutcomeStatus::NotAvailable,
        Some("the compositor does not advertise zwlr_virtual_pointer_manager_v1"),
        Vec::new(),
    ));
    assert_eq!(
        route(&missing, Function::Input, "wlr_virtual_input").state,
        Absent
    );
    assert!(!ids(&missing).contains(&"INPUT-005"));
}

fn with_a_uinput_node_for_root_only() -> Capture {
    let mut capture = load(SWAY);
    let node = each_mut(&mut capture, "kernel-input", "uinput_node")
        .next()
        .unwrap();
    set_field(node, "mode", Native::Str("0600".to_owned()));
    set_field(node, "gid", Native::U32(0));
    capture
}

#[test]
fn a_uinput_node_the_user_may_not_open_is_present_and_a_notice() {
    let capture = with_a_uinput_node_for_root_only();
    let summary = interpret(&capture);
    let kernel = route(&summary, Function::Input, "kernel_uinput");
    assert_eq!(kernel.state, Present);
    let closed = finding(&summary, "INPUT-008");
    assert!(
        closed.statement.contains("user 1000 may not open it"),
        "{}",
        closed.statement
    );
    // It rests on the node and on who the capture was taken as.
    let members: Vec<&str> = closed
        .records
        .iter()
        .map(|i| capture.records[*i].member.as_str())
        .collect();
    assert_eq!(members, ["uinput_node", "instrument_user"]);
    // The node being there does not make input present by itself: The
    // session's own routes decide, and Sway has one.
    assert_eq!(function(&summary, Function::Input).state, Present);

    // No node at all is absent.
    let none = interpret(&load(NO_WAYLAND));
    assert_eq!(route(&none, Function::Input, "kernel_uinput").state, Absent);
    assert!(!ids(&none).contains(&"INPUT-008"));
}

/// A redacted copy keeps the superuser's identifiers and replaces every
/// other, the same identifier with the same placeholder, so the bits are
/// read from it as from the capture it was made of.
#[test]
fn a_bundle_raises_the_notice_of_the_uinput_node_where_its_capture_does() {
    let capture = with_a_uinput_node_for_root_only();
    let (bundle, _) = crate::bundle::redact(&capture, crate::bundle::Asked::default());
    let node = bundle
        .records
        .iter()
        .find(|r| r.member == "uinput_node")
        .unwrap();
    for key in ["uid", "gid"] {
        assert_eq!(node.field(key).and_then(Native::as_u64), Some(0), "{key}");
    }
    let user = bundle
        .records
        .iter()
        .find(|r| r.member == "instrument_user")
        .unwrap();
    let acting = user
        .field("effective_uid")
        .and_then(Native::as_str)
        .unwrap();
    assert!(acting.starts_with("<uid-"), "{acting}");

    let summary = interpret(&bundle);
    let closed = finding(&summary, "INPUT-008");
    assert!(
        closed.statement.contains("mode 0600, user 0 and group 0")
            && closed
                .statement
                .contains(&format!("user {acting} may not open it")),
        "{}",
        closed.statement
    );
    assert_eq!(
        route(&summary, Function::Input, "kernel_uinput").state,
        route(&interpret(&capture), Function::Input, "kernel_uinput").state
    );

    // A node the user's group may write: The group is a placeholder on the
    // node and among the user's groups, and the two are still one group.
    let open = load(SWAY);
    assert!(!ids(&interpret(&open)).contains(&"INPUT-008"));
    let (bundle, _) = crate::bundle::redact(&open, crate::bundle::Asked::default());
    let summary = interpret(&bundle);
    assert!(!ids(&summary).contains(&"INPUT-008"));
    let kernel = route(&summary, Function::Input, "kernel_uinput");
    assert!(
        kernel
            .statements
            .iter()
            .any(|said| said.text.contains("may open it for writing")),
        "{:?}",
        kernel.statements
    );
}

#[test]
fn the_mode_bits_decide_by_owner_then_group_then_everyone() {
    fn may(mode: u32, owner: (u32, u32), user: (u32, u32), groups: &[u32]) -> bool {
        let text = |pair: (u32, u32)| (pair.0.to_string(), pair.1.to_string());
        let (owner, user) = (text(owner), text(user));
        let groups: Vec<String> = groups.iter().map(u32::to_string).collect();
        may_write_by_mode(mode, (&owner.0, &owner.1), (&user.0, &user.1), &groups)
    }
    let groups = [4, 995];
    // Root may always.
    assert!(may(0o600, (0, 0), (0, 0), &[]));
    // The owner's bits apply to the owner, even when the group's would allow.
    assert!(!may(0o460, (1000, 995), (1000, 1000), &groups));
    assert!(may(0o600, (1000, 0), (1000, 1000), &[]));
    // A member of the node's group, by a supplementary group or the primary.
    assert!(may(0o660, (0, 995), (1000, 1000), &groups));
    assert!(may(0o660, (0, 1000), (1000, 1000), &[]));
    assert!(!may(0o640, (0, 995), (1000, 1000), &groups));
    // Everyone else.
    assert!(!may(0o660, (0, 0), (1000, 1000), &groups));
    assert!(may(0o666, (0, 0), (1000, 1000), &[]));
}

const INPUT_CAPTURE: &str = "input-capture";

fn capture_record(member: &str, fields: Vec<(String, Native)>) -> Record {
    Record::observed_at(
        (INPUT_CAPTURE, "input.input_capture"),
        member,
        Kind::Snapshot,
        Native::Map(fields),
        2_000,
    )
}

/// The GNOME fixture with an `InputCapture` session: One zone and four
/// barriers, of which `accepted` were taken, then `more`.
fn with_an_input_capture_session(accepted: usize, more: Vec<Record>) -> Capture {
    let mut records = vec![capture_record(
        "zone",
        vec![("index".to_owned(), Native::U64(0))],
    )];
    records.extend((0..4).map(|index| {
        capture_record(
            "barrier",
            vec![
                ("id".to_owned(), Native::U32(index + 1)),
                (
                    "accepted".to_owned(),
                    Native::Bool((index as usize) < accepted),
                ),
            ],
        )
    }));
    records.extend(more);
    with_outcome(
        load(GNOME),
        INPUT_CAPTURE,
        OutcomeStatus::Ran,
        None,
        records,
    )
}

fn enable_answered(answer: Native) -> Record {
    capture_record("enable", vec![("answer".to_owned(), answer)])
}

#[test]
fn an_input_capture_session_is_present_until_a_barrier_is_crossed() {
    let route_of = |capture: &Capture| {
        route(&interpret(capture), Function::Input, "input_capture_portal").clone()
    };
    // Opened and not enabled: The portal answered, and nothing was captured.
    let opened = route_of(&with_an_input_capture_session(4, Vec::new()));
    assert_eq!(opened.state, Present);
    assert!(
        opened.statements[0]
            .text
            .contains("1 zone(s) and took 4 of 4")
    );
    assert!(opened.statements[1].text.contains("was not enabled"));

    // Enabled, and nothing crossed a barrier.
    let idle = route_of(&with_an_input_capture_session(
        4,
        vec![enable_answered(Native::Str("ok".to_owned()))],
    ));
    assert_eq!(idle.state, Present);
    assert!(idle.statements[1].text.contains("no activation"));

    // Enabled, and the portal reported an activation.
    let crossed = with_an_input_capture_session(
        4,
        vec![
            enable_answered(Native::Str("ok".to_owned())),
            capture_record("activated", Vec::new()),
            capture_record("release", Vec::new()),
        ],
    );
    let working = route_of(&crossed);
    assert_eq!(working.state, Working);
    assert!(working.statements[1].text.contains("1 activation(s)"));
    let members: Vec<&str> = working.statements[1]
        .records
        .iter()
        .map(|i| crossed.records[*i].member.as_str())
        .collect();
    assert_eq!(members, ["activated", "enable", "release"]);
}

fn with_no_barrier_accepted() -> Capture {
    with_an_input_capture_session(0, Vec::new())
}

fn with_an_input_capture_that_would_not_enable() -> Capture {
    with_an_input_capture_session(
        4,
        vec![enable_answered(Native::not_read(
            "failed: calling Enable: no EIS connection",
        ))],
    )
}

#[test]
fn a_session_with_no_barrier_or_one_that_would_not_enable_is_said() {
    let none = interpret(&with_no_barrier_accepted());
    assert_eq!(
        route(&none, Function::Input, "input_capture_portal").state,
        Present
    );
    assert!(
        finding(&none, "INPUT-009")
            .statement
            .contains("took none of the 4 barrier(s)")
    );

    let stuck = interpret(&with_an_input_capture_that_would_not_enable());
    assert_eq!(
        route(&stuck, Function::Input, "input_capture_portal").state,
        Broken
    );
    assert!(
        finding(&stuck, "INPUT-010")
            .statement
            .contains("no EIS connection")
    );

    // A session that could not be opened is broken too, and a declined
    // dialog is not.
    let failed = interpret(&with_outcome(
        load(GNOME),
        INPUT_CAPTURE,
        OutcomeStatus::Failed,
        Some("calling GetZones: the portal did not answer"),
        Vec::new(),
    ));
    assert!(ids(&failed).contains(&"INPUT-010"));
    let declined = interpret(&with_outcome(
        load(GNOME),
        INPUT_CAPTURE,
        OutcomeStatus::Refused,
        Some("the request was cancelled"),
        Vec::new(),
    ));
    assert!(!ids(&declined).contains(&"INPUT-010"));
    assert_ne!(
        route(&declined, Function::Input, "input_capture_portal").state,
        Broken
    );
}

/// The capture that read markers, with two of its buffers as a screen cast's
/// DMA-BUFs are when nothing mapped them.
fn with_buffers_that_could_not_be_read() -> Capture {
    let mut capture = load(CAPTURE_MARKERS);
    for read in capture
        .records
        .iter_mut()
        .filter(|r| r.member == "marker_read")
        .take(2)
    {
        read.payload = Native::Map(vec![
            ("outcome".to_owned(), Native::Str("not_read".to_owned())),
            (
                "reason".to_owned(),
                Native::Str("DMA-BUF not mappable".to_owned()),
            ),
            ("bytes_copied".to_owned(), Native::U64(0)),
        ]);
    }
    capture
}

#[test]
fn a_capture_that_read_markers_says_what_it_read_and_changes_no_state_by_it() {
    let capture = load(CAPTURE_MARKERS);
    let summary = interpret(&capture);
    let function = function(&summary, Function::Capture);
    // The frames arrived, which is what makes capture work. What was read of
    // them is said beside that.
    assert_eq!(function.state, Working);
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Working
    );
    let read = &function.statements[0];
    assert!(
        read.text.starts_with(
            "the pixels of 14 buffer(s) of `wlr-screencopy` were searched for a screen marker: \
             Decoded 12, found and not decodable 1, no marker found 1, not read 0"
        ),
        "{}",
        read.text
    );
    assert_eq!(read.records.len(), 14);
    assert!(
        read.records
            .iter()
            .all(|index| capture.records[*index].member == "marker_read")
    );
    assert_eq!(ids(&summary), ["CAP-007", "CAP-008"]);

    // Counters 7, 10 and 12 were never decoded, and the buffer that showed
    // 10 was found and not decodable.
    let missing = finding(&summary, "CAP-007");
    assert_eq!(missing.severity, Severity::Notice);
    assert!(
        missing
            .statement
            .contains("counters from 0 to 14, and 3 counter(s)"),
        "{}",
        missing.statement
    );
    assert!(
        missing
            .statement
            .contains("1 buffer(s) that arrived in those gaps were searched and not decoded"),
        "{}",
        missing.statement
    );
    let undecodable = finding(&summary, "CAP-008");
    assert_eq!(undecodable.records.len(), 1);
    assert_eq!(
        capture.records[undecodable.records[0]]
            .field("outcome")
            .and_then(Native::as_str),
        Some("not_decodable")
    );

    // A capture that read no pixel says nothing of markers.
    let plain = interpret(&load(SWAY));
    assert!(plain.functions.iter().all(|f| {
        f.statements
            .iter()
            .all(|s| !s.text.contains("screen marker"))
    }));
    assert!(!ids(&plain).iter().any(|id| id.starts_with("CAP-00")));
}

#[test]
fn buffers_whose_memory_was_not_read_are_a_finding_with_the_reason() {
    let summary = interpret(&with_buffers_that_could_not_be_read());
    let unread = finding(&summary, "CAP-009");
    assert_eq!(unread.severity, Severity::Notice);
    assert_eq!(unread.records.len(), 2);
    assert!(
        unread
            .statement
            .contains("the pixels of 2 of 14 buffer(s) of `wlr-screencopy` were not read"),
        "{}",
        unread.statement
    );
    assert!(unread.statement.contains("2: DMA-BUF not mappable"));
    // Capture still works: The buffers arrived.
    assert_eq!(function(&summary, Function::Capture).state, Working);
}

#[test]
fn a_dma_buf_read_through_the_helper_names_its_path_and_a_refusal_is_a_finding() {
    let capture = load(CAST_MARKERS);
    let summary = interpret(&capture);
    let function = function(&summary, Function::Capture);
    assert_eq!(function.state, Working);
    let said: Vec<&str> = function
        .statements
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        said.iter().any(|text| text.starts_with(
            "the pixels of 9 buffer(s) of `portal-screencast` were searched for a screen \
             marker: Decoded 7, found and not decodable 0, no marker found 1, not read 1"
        )),
        "{said:?}"
    );
    let path = function
        .statements
        .iter()
        .find(|s| s.text.contains("read path"))
        .unwrap();
    assert_eq!(
        path.text,
        "9 buffer(s) of `portal-screencast` went through the read path \"helper mmap, \
         read-only, synced\""
    );
    assert_eq!(path.records.len(), 9);

    // The one the driver refused is both: Not read, and refused by the path
    // that was tried.
    let refused = finding(&summary, "CAP-012");
    assert_eq!(refused.severity, Severity::Notice);
    assert_eq!(refused.records.len(), 1);
    assert!(
        refused.statement.starts_with(
            "1 buffer(s) of `portal-screencast` were to be read through a mapping of the \
             instrument's own, and it was refused (the instrument's DMA-BUF helper did not \
             read it: DMA_BUF_IOCTL_SYNC at the start of the read was refused"
        ),
        "{}",
        refused.statement
    );
    assert_eq!(finding(&summary, "CAP-009").records, refused.records);
    // Counter 4 was in the buffer that was not read.
    assert!(ids(&summary).contains(&"CAP-007"));

    // A buffer that was not read and names no path was tried through none:
    // What a capture without the helper holds raises nothing more than it did.
    assert!(!ids(&interpret(&with_buffers_that_could_not_be_read())).contains(&"CAP-012"));
    // The header's cost of pixel reading counts the rows copied, and the
    // buffer that was not read.
    let cost = capture
        .instrument
        .as_ref()
        .and_then(|instrument| instrument.pixel_reading.as_ref())
        .unwrap();
    assert_eq!((cost.buffers_searched, cost.buffers_not_read), (8, 1));
    assert_eq!(cost.bytes_copied, 3 * 14_745_600 + 5 * 168 * 10_240);
}

/// A screen cast asked for the cursor as metadata, with the pointer moving.
const CAST_CURSOR: &str =
    include_str!("../../../tests/fixtures/captures/sway-screencast-cursor.json");

/// The same cast with the cursor block taken out of every buffer, which is a
/// producer that was asked for the cursor as metadata and sent none.
fn with_a_cursor_that_never_came() -> Capture {
    let mut capture = load(CAST_CURSOR);
    for buffer in capture
        .records
        .iter_mut()
        .filter(|r| r.mechanism_id == CAST && r.member == "buffer")
    {
        let Native::Map(fields) = &mut buffer.payload else {
            continue;
        };
        for (key, value) in fields.iter_mut() {
            if let (true, Native::Map(metas)) = (key == "metas", value) {
                metas.retain(|(name, _)| name != "Cursor");
            }
        }
    }
    capture
}

#[test]
fn cursor_metadata_is_a_statement_of_the_route_and_one_that_never_came_a_finding() {
    let capture = load(CAST_CURSOR);
    let summary = interpret(&capture);
    let cast = route(&summary, Function::Capture, CAST_ROUTE);
    assert_eq!(cast.state, Working);
    let cursor = cast
        .statements
        .iter()
        .find(|s| s.text.contains("cursor metadata"))
        .unwrap();
    assert_eq!(
        cursor.text,
        "7 of 7 buffer(s) carried cursor metadata, 6 of them naming a cursor: The position \
         changed in 4 buffer(s) and the image 1 time(s), among 2 bitmap(s)"
    );
    assert_eq!(cursor.records.len(), 7);
    assert!(
        cursor
            .records
            .iter()
            .all(|index| capture.records[*index].member == "buffer")
    );
    assert!(!ids(&summary).contains(&"CAP-013"));

    let never = interpret(&with_a_cursor_that_never_came());
    let missing = finding(&never, "CAP-013");
    assert_eq!(missing.severity, Severity::Notice);
    assert_eq!(
        missing.statement,
        "the cursor was asked for as metadata, and none of the 7 buffer(s) that arrived carried \
         a cursor metadata block"
    );
    // It rests on the request, and the route still works: The buffers came.
    assert_eq!(missing.records.len(), 1);
    assert_eq!(route(&never, Function::Capture, CAST_ROUTE).state, Working);

    // A cast that asked for the cursor in the frames says nothing of it.
    let embedded = interpret(&load(GNOME_CAST));
    assert!(
        route(&embedded, Function::Capture, CAST_ROUTE)
            .statements
            .iter()
            .all(|s| !s.text.contains("cursor"))
    );
}

#[test]
fn the_animation_is_a_driver_and_its_capture_says_nothing_of_capture() {
    let capture = load(SCREEN_ANIMATE);
    assert_eq!(capture.dissectors[0].mechanism_id, "animate-screen");
    assert!(capture.dissectors[0].gates.side_effects);
    let summary = interpret(&capture);
    // It exercised no capture route, and raises nothing.
    assert_eq!(function(&summary, Function::Capture).state, NotExamined);
    assert!(summary.findings.is_empty(), "{:?}", ids(&summary));
    // A statement that names it calls it a driver and never a dissector.
    let mut failed = capture.clone();
    fall_short(
        &mut failed,
        "animate-screen",
        OutcomeStatus::Failed,
        "the Wayland connection broke",
    );
    assert_eq!(kind_of("animate-screen"), "driver");
    assert_eq!(kind_of("input-witness"), "dissector");
    assert!(to_text(&interpret(&failed)).contains("Findings: 0"));
}

/// An injector that was told to wait for a witness window, and a witness
/// that was never given the keyboard focus.
const INJECT_WAITED: &str =
    include_str!("../../../tests/fixtures/captures/kwin-inject-waited.json");
const WITNESS_UNFOCUSED: &str =
    include_str!("../../../tests/fixtures/captures/kwin-witness-unfocused.json");

#[test]
fn an_injector_that_sent_nothing_for_want_of_a_focused_witness_says_nothing_of_its_route() {
    let summary = interpret(&load(INJECT_WAITED));
    let libei = route(&summary, Function::Input, "libei_portal");
    // Not absent, which a route is that was looked for and is not there.
    assert_eq!(libei.state, NotExamined);
    let said = libei
        .statements
        .iter()
        .find(|s| s.text.contains("sent nothing through it"))
        .unwrap();
    assert!(said.text.contains("waited 20000 ms"), "{}", said.text);
    assert_eq!(said.records, [0]);
    let raised = finding(&summary, "INPUT-011");
    assert_eq!(raised.records, [0]);
    assert!(!summary.fails(true));

    // The witness's own capture says the same of itself and raises nothing
    // of an injection.
    let witnessed = interpret(&load(WITNESS_UNFOCUSED));
    assert!(!ids(&witnessed).contains(&"INPUT-011"));
}

#[test]
fn every_finding_in_the_catalog_is_raised_by_some_capture() {
    let mut captures: Vec<Capture> = FIXTURES.into_iter().map(load).collect();
    captures.extend(vec![
        load(KWIN_IDLE),
        without_a_boot_identifier(),
        with_no_session_in_the_foreground(),
        with_session_properties_that_were_not_read(&["active"]),
        with_a_display_that_did_not_answer(),
        with_a_display_variable_and_no_socket(),
        with_an_old_remote_desktop(),
        with_a_frontend_that_did_not_describe_itself(),
        with_xruns(),
        with_a_malformed_dump(),
        with_frames_that_all_failed(),
        with_screencopy_frames_that_never_came(),
        with_a_screen_cast_that_delivered_no_buffer(),
        with_a_screen_cast_that_could_not_be_opened(),
        with_a_connection_that_closed(),
        with_no_device_resumed(),
        with_a_connection_that_could_not_be_opened(),
        with_a_portal_a_session_started(),
        with_a_text_that_lost_a_character(),
        with_an_injector_that_failed(),
        with_an_injector_that_was_refused(),
        with_a_uinput_node_for_root_only(),
        with_no_barrier_accepted(),
        with_an_input_capture_that_would_not_enable(),
        with_a_data_control_watcher_that_failed(),
        with_a_read_that_timed_out(),
        with_a_portal_clipboard_that_was_not_enabled(),
        with_a_send_that_could_not_be_written(),
        with_a_display_configuration_that_lists_no_monitor(),
        with_no_interface_that_changes_outputs(),
        with_a_display_service_that_would_not_start(),
        with_an_output_answer(1, "failed"),
        with_an_output_answer(0, "failed"),
        with_an_output_that_was_not_restored(),
        without_the_audio_sink(SWAY_STAGE5),
        with_an_audio_stream_that_failed(AUDIO_PLAY, PLAY_STREAM),
        with_a_monitor_stream_that_delivered_nothing(),
        with_markers_expected(5),
        load(CAPTURE_MARKERS),
        load(CAST_MARKERS),
        with_a_cursor_that_never_came(),
        with_buffers_that_could_not_be_read(),
        with_a_monitor_given_for_a_virtual_one(),
        with_a_virtual_output_left_behind(),
        with_a_token_the_portal_did_not_take(6_000_000_000),
        with_a_mutter_that_declares_other_arguments(),
        with_a_kwin_that_refused_at_the_apply(),
        load(SOAK_LOADED),
        load(SOAK_CAPPED),
        load(SOAK_KILLED),
        load(INJECT_WAITED),
        load(SOAK_LOCKED),
        load(SESSION_INHIBIT),
        load(INJECT_TOUCH_WLR),
        load(DMABUF_REFUSED),
        load(WALL_CLOCK),
        with_a_touch_sent_to_no_region(),
    ]);
    let raised: BTreeSet<&str> = captures
        .iter()
        .flat_map(|c| interpret(c).findings)
        .map(|f| f.id)
        .collect();
    let catalog: BTreeSet<&str> = findings::CATALOG.iter().map(|k| k.id).collect();
    assert_eq!(raised, catalog);
}

// ── Captures that list no dissectors ────────────────────────────────────────

#[test]
fn a_capture_of_one_dissector_examines_only_what_that_dissector_reads() {
    // What `dsisee portal diagnose --out` writes: the portal's records only.
    let mut capture = load(GNOME);
    capture.records.retain(|r| r.mechanism_id == "portal");
    capture.dissectors.retain(|d| d.mechanism_id == "portal");
    let summary = interpret(&capture);
    assert_eq!(
        states(&summary),
        [
            NotExamined,
            NotExamined,
            Present,
            Present,
            Present,
            Present,
            NotExamined,
            NotExamined
        ]
    );
    // Capture is present on the portal's record alone, and says that the
    // PipeWire half of that route is not known.
    let by_portal = route(&summary, Function::Capture, "screen_cast_portal");
    assert!(by_portal.statements.iter().any(|s| {
        s.text
            .starts_with("only the portal half of this route is known")
    }));
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        NotExamined
    );
    let session = function(&summary, Function::Session);
    assert!(
        session.statements[0]
            .text
            .contains("lists no `compositor-identity` dissector")
    );
}

#[test]
fn an_empty_capture_examines_nothing_and_has_no_overall_state() {
    let mut capture = load(SWAY);
    capture.records.clear();
    capture.dissectors.clear();
    let summary = interpret(&capture);
    assert!(states(&summary).iter().all(|s| *s == NotExamined));
    assert_eq!(summary.overall.state, None);
    assert_eq!(summary.overall.not_examined, 8);
    assert!(to_text(&summary).contains("Overall: nothing was examined"));
    assert!(!summary.fails(true));
}

// ── Text ────────────────────────────────────────────────────────────────────

#[test]
fn record_indexes_fold_into_ranges() {
    assert_eq!(index_ranges(&[4, 2, 3, 9, 11, 12, 2]), "2-4, 9, 11-12");
    assert_eq!(index_ranges(&[7]), "7");
    assert_eq!(index_ranges(&[]), "");
    // Many ranges: The first ones are named, and how many records remain.
    let every_other: Vec<usize> = (0..40).map(|n| n * 2).collect();
    assert_eq!(
        index_ranges(&every_other),
        "0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, and 28 more, every one in the JSON report"
    );
    let at_the_limit: Vec<usize> = (0..MOST_RANGES_SHOWN).map(|n| n * 2).collect();
    assert!(!index_ranges(&at_the_limit).contains("more"));
}

#[test]
fn the_text_names_every_function_in_order_and_what_each_statement_rests_on() {
    let text = to_text(&interpret(&load(NO_WAYLAND)));
    let positions: Vec<usize> = [
        "\nSession ",
        "\nCompositor and protocols ",
        "\nPortal ",
        "\nCapture ",
        "\nInput ",
        "\nClipboard ",
        "\nAudio ",
        "\nOutputs ",
    ]
    .iter()
    .map(|name| text.find(name).unwrap())
    .collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(text.contains("XDG_SESSION_TYPE is `x11`  [record 1]"));
    assert!(text.contains("[dissector outcome: wayland-registry]"));
    assert!(text.contains("WL-001  problem  No Wayland display in this session"));
    assert!(text.contains("What to do:"));
}

#[test]
fn the_json_form_names_states_and_functions_in_snake_case() {
    let json = serde_json::to_value(interpret(&failures_on_kwin())).unwrap();
    assert_eq!(json["functions"][1]["function"], "compositor_and_protocols");
    assert_eq!(json["functions"][2]["state"], "not_examined");
    assert_eq!(json["functions"][4]["state"], "assumed");
    assert_eq!(json["functions"][4]["routes"][0]["route"], "libei_portal");
    // The outputs are advertised and nothing read them, which is the worst
    // of the states that were examined.
    assert_eq!(json["overall"]["state"], "present");
    assert_eq!(json["findings"][0]["severity"], "problem");
    assert!(json["findings"][0]["dissectors"].is_array());
}

// ── Clipboard, outputs and audio ────────────────────────────────────────────

#[test]
fn a_wlroots_desktop_reads_the_clipboard_by_protocol_and_changes_outputs_by_protocol() {
    let summary = interpret(&load(SWAY_STAGE5));
    assert_eq!(function(&summary, Function::Clipboard).state, Working);
    let ext = route(&summary, Function::Clipboard, "ext_data_control");
    assert_eq!(ext.state, Working);
    assert!(ext.statements.iter().any(|s| s.text.contains("read whole")));
    assert_eq!(
        route(&summary, Function::Clipboard, "wlr_data_control").state,
        Working
    );
    // The wlr portal backend exports no Clipboard, and nothing is missing.
    assert_eq!(
        route(&summary, Function::Clipboard, "portal_clipboard").state,
        Absent
    );
    assert!(!ids(&summary).iter().any(|id| id.starts_with("CLIP-")));

    assert_eq!(function(&summary, Function::Outputs).state, Working);
    assert_eq!(
        route(&summary, Function::Outputs, "wl_output").state,
        Working
    );
    assert_eq!(
        route(&summary, Function::Outputs, "wlr_output_management").state,
        Working
    );
    for other in ["mutter_display_config", "kscreen"] {
        assert_eq!(
            route(&summary, Function::Outputs, other).state,
            Absent,
            "{other}"
        );
    }
    // KDE's protocol is another desktop's, and its absence here is no fault.
    let kde = route(&summary, Function::Outputs, "kde_output_management");
    assert!(kde.has_dissector);
    assert_eq!(kde.state, Absent);
    // 1.5 from the output manager, 2 from wl_output.
    let fractional = finding(&summary, "OUT-006");
    assert!(
        fractional.statement.contains("1.5"),
        "{}",
        fractional.statement
    );
    assert_eq!(fractional.severity, Severity::Info);

    assert_eq!(function(&summary, Function::Audio).state, Working);
    let playback = route(&summary, Function::Audio, "pipewire_playback");
    assert!(
        playback
            .statements
            .iter()
            .any(|s| s.text.contains("S32LE 48000 Hz 2 ch"))
    );
    assert_eq!(
        route(&summary, Function::Audio, "pipewire_recording").state,
        Present
    );
}

#[test]
fn gnome_offers_neither_data_control_protocol_and_that_is_an_observation() {
    let summary = interpret(&load(GNOME_STAGE5));
    // The portal is the one route, and a session with the clipboard enabled
    // shows it working.
    assert_eq!(function(&summary, Function::Clipboard).state, Working);
    for protocol in ["ext_data_control", "wlr_data_control"] {
        assert_eq!(route(&summary, Function::Clipboard, protocol).state, Absent);
    }
    assert_eq!(
        route(&summary, Function::Clipboard, "portal_clipboard").state,
        Working
    );
    let observation = finding(&summary, "CLIP-002");
    assert_eq!(observation.severity, Severity::Info);
    assert!(!ids(&summary).contains(&"CLIP-001"));

    // Outputs are read from Mutter, and nothing here changes them.
    assert_eq!(
        route(&summary, Function::Outputs, "mutter_display_config").state,
        Working
    );
    assert_eq!(
        route(&summary, Function::Outputs, "wlr_output_management").state,
        Absent
    );
    assert!(!ids(&summary).contains(&"OUT-002"));
    // A suspended sink is there, and no observation shows sound.
    assert_eq!(function(&summary, Function::Audio).state, Present);
    assert!(!summary.fails(false));
}

#[test]
fn the_portal_route_is_present_from_the_portals_own_records_when_no_session_was_opened() {
    // The portal exports Clipboard and RemoteDesktop, and no dialog was shown.
    let summary = interpret(&load(GNOME));
    let portal = route(&summary, Function::Clipboard, "portal_clipboard");
    assert_eq!(portal.state, Present);
    assert!(portal.statements[0].text.contains("permission dialog"));
    assert_eq!(function(&summary, Function::Clipboard).state, Present);

    // Without the portal's records nothing is known of that route.
    let mut unread = load(GNOME);
    fall_short(&mut unread, "portal", OutcomeStatus::Failed, "no reply");
    let summary = interpret(&unread);
    assert_eq!(
        route(&summary, Function::Clipboard, "portal_clipboard").state,
        NotExamined
    );
}

fn with_a_data_control_watcher_that_failed() -> Capture {
    let mut capture = load(SWAY_STAGE5);
    fall_short(
        &mut capture,
        "ext-data-control",
        OutcomeStatus::Failed,
        "the Wayland connection while waiting for events: Protocol error 0",
    );
    capture
}

fn with_a_read_that_timed_out() -> Capture {
    let mut capture = load(SWAY_STAGE5);
    for record in each_mut(&mut capture, "ext-data-control", "received") {
        set_field(record, "complete", Native::Bool(false));
        set_field(record, "ended", Native::Str("timed_out".to_owned()));
    }
    capture
}

fn with_a_portal_clipboard_that_was_not_enabled() -> Capture {
    let mut capture = load(GNOME_STAGE5);
    for record in each_mut(&mut capture, "portal-clipboard", "clipboard_enabled") {
        set_field(record, "enabled", Native::Bool(false));
    }
    capture
}

fn with_a_send_that_could_not_be_written() -> Capture {
    let mut capture = load(CLIPBOARD_SET);
    for record in each_mut(&mut capture, "set-wlr-data-control", "send") {
        set_field(
            record,
            "bytes_written",
            Native::not_read("Broken pipe (os error 32)"),
        );
    }
    capture
}

#[test]
fn a_clipboard_route_that_was_reached_and_failed_is_broken() {
    let failed = interpret(&with_a_data_control_watcher_that_failed());
    assert_eq!(
        route(&failed, Function::Clipboard, "ext_data_control").state,
        Broken
    );
    assert_eq!(function(&failed, Function::Clipboard).state, Broken);
    assert!(
        finding(&failed, "CLIP-003")
            .statement
            .contains("Protocol error")
    );

    // A read that did not end is a notice about that read, and the route
    // still read the selections.
    let cut = interpret(&with_a_read_that_timed_out());
    assert_eq!(
        route(&cut, Function::Clipboard, "ext_data_control").state,
        Working
    );
    assert!(finding(&cut, "CLIP-004").statement.contains("timed_out"));

    let disabled = interpret(&with_a_portal_clipboard_that_was_not_enabled());
    assert_eq!(
        route(&disabled, Function::Clipboard, "portal_clipboard").state,
        Broken
    );
    assert!(
        finding(&disabled, "CLIP-005")
            .statement
            .contains("not enabled")
    );
}

#[test]
fn a_clipboard_set_makes_its_route_work_and_a_failed_write_breaks_it() {
    let set = interpret(&load(CLIPBOARD_SET));
    let wlr = route(&set, Function::Clipboard, "wlr_data_control");
    assert_eq!(wlr.state, Working);
    assert!(
        wlr.statements
            .iter()
            .any(|s| s.text.contains("asked for and written 1 time"))
    );
    assert_eq!(function(&set, Function::Clipboard).state, Working);
    // A driver's capture examines nothing else.
    assert_eq!(function(&set, Function::Outputs).state, NotExamined);

    let broken = interpret(&with_a_send_that_could_not_be_written());
    assert_eq!(
        route(&broken, Function::Clipboard, "wlr_data_control").state,
        Broken
    );
    assert!(
        finding(&broken, "CLIP-006")
            .statement
            .contains("could not be written")
    );

    // A driver that failed is called a driver.
    let mut failed = load(CLIPBOARD_SET);
    fall_short(
        &mut failed,
        "set-wlr-data-control",
        OutcomeStatus::Failed,
        "writing to the Wayland display: Broken pipe",
    );
    let said = to_text(&interpret(&failed));
    assert!(
        said.contains("the `set-wlr-data-control` driver failed"),
        "{said}"
    );
    assert!(
        said.contains("driver outcome: set-wlr-data-control"),
        "{said}"
    );
}

fn with_a_display_configuration_that_lists_no_monitor() -> Capture {
    let mut capture = load(GNOME_STAGE5);
    for record in each_mut(&mut capture, "mutter-display-config", "current_state") {
        set_field(record, "monitors", Native::List(Vec::new()));
    }
    capture
}

/// A display configuration service nobody owns, as the dissector leaves it:
/// One `service` record that says whether the bus can start it, then the
/// start the instrument asked for when `woken` gives its result, and an
/// outcome of not available.
fn with_an_unowned_service(
    fixture: &str,
    (mechanism, bus_name): (&'static str, &str),
    activatable: Option<bool>,
    woken: Option<Result<&str, &str>>,
) -> Capture {
    let mut capture = load(fixture);
    let at = capture
        .records
        .iter()
        .position(|r| r.mechanism_id == mechanism)
        .unwrap();
    let prefix = capture.records[at].finding_prefix.clone();
    capture.records.retain(|r| r.mechanism_id != mechanism);
    let service = |ns: u64| {
        let mut fields = vec![
            ("bus_name".to_owned(), Native::Str(bus_name.to_owned())),
            ("has_owner".to_owned(), Native::Bool(false)),
            ("owner".to_owned(), Native::Null),
        ];
        if let Some(listed) = activatable {
            fields.push(("activatable".to_owned(), Native::Bool(listed)));
        }
        let mut record = Record::observed_at(
            (mechanism, ""),
            "service",
            Kind::Snapshot,
            Native::Map(fields),
            ns,
        );
        record.finding_prefix.clone_from(&prefix);
        record
    };
    let mut added = vec![service(1_000)];
    if let Some(result) = woken {
        let mut activation = Record::observed_at(
            (mechanism, ""),
            "service_activation",
            Kind::Snapshot,
            Native::Map(vec![
                ("bus_name".to_owned(), Native::Str(bus_name.to_owned())),
                (
                    "requested_by".to_owned(),
                    Native::Str("the instrument, because --wake-services was given".to_owned()),
                ),
                (
                    "result".to_owned(),
                    match result {
                        Ok(answer) => Native::Str(answer.to_owned()),
                        Err(why) => Native::not_read(why),
                    },
                ),
            ]),
            182_000_000,
        );
        activation.finding_prefix.clone_from(&prefix);
        let stamp = |role: &str, value_ns: u64| crate::timing::Stamp {
            clock: crate::timing::ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        activation.stamps = vec![
            stamp("requested", 2_000_000),
            stamp("answered", 182_000_000),
        ];
        added.push(activation);
        added.push(service(183_000_000));
    }
    let count = added.len();
    // In the place the dissector's records were, so every other index holds.
    capture.records.splice(at..at, added);
    let outcome = outcome_mut(&mut capture, mechanism);
    outcome.status = OutcomeStatus::NotAvailable;
    outcome.record_count = count;
    outcome.detail = Some(format!("the bus name {bus_name} has no owner"));
    capture
}

const MUTTER_BUS: (&str, &str) = ("mutter-display-config", "org.gnome.Mutter.DisplayConfig");
const KSCREEN_BUS: (&str, &str) = ("kscreen", "org.kde.KScreen");

fn with_no_interface_that_changes_outputs() -> Capture {
    with_an_unowned_service(GNOME_STAGE5, MUTTER_BUS, Some(false), None)
}

fn with_a_display_service_that_would_not_start() -> Capture {
    with_an_unowned_service(
        GNOME_STAGE5,
        KSCREEN_BUS,
        Some(true),
        Some(Err(
            "asking the bus to start org.kde.KScreen: the launcher exited with status 1",
        )),
    )
}

/// The output change fixture, with the compositor's answer to one of its
/// configurations replaced: Zero is the test, one the apply.
fn with_an_output_answer(configuration: u64, answer: &str) -> Capture {
    let mut capture = load(OUTPUT_SET);
    for record in capture.records.iter_mut().filter(|r| {
        r.member.starts_with("configuration.")
            && r.field("configuration").and_then(Native::as_u64) == Some(configuration)
    }) {
        record.member = format!("configuration.{answer}");
    }
    capture
}

fn with_an_output_that_was_not_restored() -> Capture {
    let mut capture = load(OUTPUT_SET);
    for record in each_mut(&mut capture, "set-wlr-output", "state_after") {
        set_field(record, "restored", Native::Bool(false));
    }
    capture
}

fn with_a_restore_that_was_not_answered() -> Capture {
    let mut capture = with_an_output_that_was_not_restored();
    let restore = capture
        .records
        .iter()
        .find(|r| r.field("purpose").and_then(Native::as_str) == Some("restore"))
        .and_then(|r| r.field("configuration").and_then(Native::as_u64))
        .unwrap();
    capture.records.retain(|r| {
        !(r.member.starts_with("configuration.")
            && r.field("configuration").and_then(Native::as_u64) == Some(restore))
    });
    capture
}

#[test]
fn an_output_change_is_read_from_the_compositors_answers() {
    let changed = interpret(&load(OUTPUT_SET));
    let wlr = route(&changed, Function::Outputs, "wlr_output_management");
    assert_eq!(wlr.state, Working);
    assert!(wlr.statements.iter().any(|s| {
        s.text
            .contains("tested, applied and answered with `succeeded`")
    }));
    assert!(!ids(&changed).iter().any(|id| id.starts_with("OUT-")));

    // A refusal at the test is the compositor's answer: Nothing is broken.
    let refused = interpret(&with_an_output_answer(0, "failed"));
    assert!(finding(&refused, "OUT-005").statement.contains("`failed`"));
    assert_ne!(
        route(&refused, Function::Outputs, "wlr_output_management").state,
        Broken
    );

    let failed = interpret(&with_an_output_answer(1, "failed"));
    assert_eq!(
        route(&failed, Function::Outputs, "wlr_output_management").state,
        Broken
    );
    assert!(
        finding(&failed, "OUT-003")
            .statement
            .contains("test succeeded")
    );

    let stuck = interpret(&with_an_output_that_was_not_restored());
    assert_eq!(function(&stuck, Function::Outputs).state, Broken);
    assert_eq!(finding(&stuck, "OUT-004").severity, Severity::Problem);
    assert!(
        finding(&stuck, "OUT-004")
            .statement
            .contains("not in the state it was in before")
    );

    // A restore that was sent and never answered is said as that, and names
    // the request beside the two states.
    let unanswered = interpret(&with_a_restore_that_was_not_answered());
    assert_eq!(function(&unanswered, Function::Outputs).state, Broken);
    let finding = finding(&unanswered, "OUT-004");
    assert!(finding.statement.contains("holds no answer"));
    assert_eq!(finding.records.len(), 3);
}

#[test]
fn an_interface_that_describes_no_output_and_a_desktop_that_cannot_resize_are_said() {
    let empty = interpret(&with_a_display_configuration_that_lists_no_monitor());
    assert_eq!(
        route(&empty, Function::Outputs, "mutter_display_config").state,
        Broken
    );
    assert!(finding(&empty, "OUT-001").statement.contains("0 output(s)"));

    let fixed = interpret(&with_no_interface_that_changes_outputs());
    assert!(
        finding(&fixed, "OUT-002")
            .statement
            .contains("no interface that changes an output")
    );
    // The outputs are still read, so the function is not absent.
    assert_eq!(function(&fixed, Function::Outputs).state, Working);
}

// ── KDE's outputs: The protocol KWin describes them through ────────────────

const KDE_DEVICE: &str = "kde-output-device";

fn kde_event(member: &str, fields: Vec<(&str, Native)>) -> Record {
    Record::observed_at(
        (KDE_DEVICE, "output.kde_output_device"),
        member,
        Kind::Event,
        Native::Map(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        ),
        9_000_000_000,
    )
}

/// One output as `kde_output_device_v2` announces it, bound at the version
/// this build describes on a compositor that advertises a later one.
fn kde_device_records(with_current_mode: bool) -> Vec<Record> {
    let device = || ("device", Native::U32(64));
    let mode = || ("mode", Native::U64(101));
    let mut bound = kde_event(
        "global_bound",
        vec![
            ("interface", Native::Str("kde_output_device_v2".to_owned())),
            ("version", Native::U32(11)),
            ("advertised_version", Native::U32(16)),
            ("global", Native::U32(64)),
            ("later_events", Native::not_read("bound at version 11")),
        ],
    );
    bound.kind = Kind::Snapshot;
    let mut records = vec![
        bound,
        kde_event(
            "device.name",
            vec![device(), ("name", Native::Str("DP-1".to_owned()))],
        ),
        kde_event("device.mode", vec![device(), mode()]),
        kde_event(
            "device.scale",
            vec![device(), ("factor", Native::F64(1.25))],
        ),
        kde_event(
            "mode.size",
            vec![
                mode(),
                device(),
                ("width", Native::I32(3840)),
                ("height", Native::I32(2160)),
            ],
        ),
        kde_event(
            "mode.refresh",
            vec![mode(), device(), ("refresh", Native::I32(60_000))],
        ),
    ];
    if with_current_mode {
        records.insert(3, kde_event("device.current_mode", vec![device(), mode()]));
    }
    records
}

/// The KDE fixture as a build with the device dissector writes it on a
/// `KWin` session: The devices read, and `org.kde.KScreen` neither owned
/// nor activatable, as on Plasma 6.8.2.
fn kwin_with_its_devices(with_current_mode: bool) -> Capture {
    let mut capture = with_an_unowned_service(SWAY_STAGE5, KSCREEN_BUS, Some(false), None);
    for version in each_mut(&mut capture, "compositor-identity", "compositor_version") {
        set_field(version, "compositor", Native::Str("KWin".to_owned()));
    }
    let mut capture = with_outcome(
        capture,
        KDE_DEVICE,
        OutcomeStatus::Ran,
        None,
        kde_device_records(with_current_mode),
    );
    capture.dissectors.last_mut().unwrap().function = "outputs".to_owned();
    capture
}

#[test]
fn kde_outputs_work_from_the_records_of_kwins_own_interface() {
    let capture = kwin_with_its_devices(true);
    let summary = interpret(&capture);
    let device = route(&summary, Function::Outputs, "kde_output_device");
    assert_eq!(device.state, Working);
    let described = device
        .statements
        .iter()
        .find(|s| s.text.contains("described with a current mode"))
        .expect("the outputs are stated");
    assert!(described.text.contains("DP-1"), "{}", described.text);
    assert!(
        described
            .records
            .iter()
            .all(|index| capture.records[*index].mechanism_id == KDE_DEVICE)
    );
    // What a later version of the interface carries was not read, and that
    // is said on the records that hold both versions.
    let partly = device
        .statements
        .iter()
        .find(|s| s.text.contains("a later version of the interface"))
        .expect("the version is stated");
    assert_eq!(capture.records[partly.records[0]].member, "global_bound");
}

/// One output as `KWin` 6.8 announces it: The registry bound, the device it
/// handed out under the object's own number, and the order of the outputs.
fn kde_registry_records() -> Vec<Record> {
    let device = || ("device", Native::U32(4_278_190_080));
    let mode = || ("mode", Native::U64(4_278_190_081));
    let bound = |interface: &str, version: u32, global: u32| {
        let mut record = kde_event(
            "global_bound",
            vec![
                ("interface", Native::Str(interface.to_owned())),
                ("version", Native::U32(version)),
                ("advertised_version", Native::U32(version)),
                ("global", Native::U32(global)),
            ],
        );
        record.kind = Kind::Snapshot;
        record
    };
    vec![
        bound("kde_output_device_registry_v2", 26, 31),
        bound("kde_output_order_v1", 1, 62),
        kde_event("registry.output", vec![device()]),
        kde_event(
            "device.name",
            vec![device(), ("name", Native::Str("Virtual-1".to_owned()))],
        ),
        kde_event("device.mode", vec![device(), mode()]),
        kde_event("device.current_mode", vec![device(), mode()]),
        kde_event("device.scale", vec![device(), ("factor", Native::F64(1.0))]),
        kde_event("device.done", vec![device()]),
        kde_event(
            "mode.size",
            vec![
                mode(),
                device(),
                ("width", Native::I32(1280)),
                ("height", Native::I32(800)),
            ],
        ),
        kde_event(
            "mode.refresh",
            vec![mode(), device(), ("refresh", Native::I32(74_994))],
        ),
        kde_event(
            "order.output",
            vec![("output_name", Native::Str("Virtual-1".to_owned()))],
        ),
        kde_event("order.done", Vec::new()),
    ]
}

/// The capture of `KWin` 6.8.2 as this build's device dissector writes it.
fn kwin_6_8_with_its_devices() -> Capture {
    let mut capture = load(KWIN_IDLE);
    capture.dissectors.retain(|d| d.mechanism_id != KDE_DEVICE);
    let mut capture = with_outcome(
        capture,
        KDE_DEVICE,
        OutcomeStatus::Ran,
        None,
        kde_registry_records(),
    );
    capture.dissectors.last_mut().unwrap().function = "outputs".to_owned();
    capture
}

#[test]
fn kde_outputs_work_from_the_registrys_devices_and_say_they_came_that_way() {
    let capture = kwin_6_8_with_its_devices();
    let summary = interpret(&capture);
    let device = route(&summary, Function::Outputs, "kde_output_device");
    assert_eq!(device.state, Working);
    let said = route_text(&summary, "kde_output_device");
    assert!(
        said.contains("advertised: kde_output_device_registry_v2"),
        "{said}"
    );
    let through = device
        .statements
        .iter()
        .find(|s| {
            s.text
                .starts_with("read through kde_output_device_registry_v2")
        })
        .expect("the interface is stated");
    assert!(
        through
            .text
            .contains("announced 1 kde_output_device_v2 object(s)"),
        "{}",
        through.text
    );
    // It rests on the bind of the registry and on the device it announced.
    let members: Vec<&str> = through
        .records
        .iter()
        .map(|index| capture.records[*index].member.as_str())
        .collect();
    assert_eq!(members, ["global_bound", "registry.output"]);
    assert!(!said.contains("kde_output_device_v2 global(s)"), "{said}");
    assert!(
        said.contains("1 output(s) described with a current mode: Virtual-1"),
        "{said}"
    );
    assert!(
        said.contains("kde_output_order_v1 gives the order: Virtual-1"),
        "{said}"
    );

    // The output is described as the device's events have it.
    let described = crate::lens::outputs::described(&capture.records);
    let seen = described
        .iter()
        .find(|output| output.source == KDE_DEVICE)
        .unwrap();
    assert_eq!(seen.id, 4_278_190_080);
    assert_eq!(seen.name.as_deref(), Some("Virtual-1"));
    assert_eq!((seen.width, seen.height), (Some(1280), Some(800)));
    assert_eq!(seen.refresh_mhz, Some(74_994));

    // The registry among the globals shows a KWin session, as a device
    // global does, so the missing D-Bus service is still no problem.
    assert!(route_text(&summary, "kscreen").contains("KWin describes outputs"));
    assert!(!ids(&summary).iter().any(|id| id.starts_with("OUT-")));
}

#[test]
fn kde_outputs_read_from_one_global_for_each_output_say_so() {
    let summary = interpret(&kwin_with_its_devices(true));
    let said = route_text(&summary, "kde_output_device");
    assert!(
        said.contains("read through 1 kde_output_device_v2 global(s), one for each output"),
        "{said}"
    );
    assert!(!said.contains("kde_output_device_registry_v2,"), "{said}");
}

#[test]
fn a_registry_an_older_build_did_not_bind_leaves_the_route_present_and_unread() {
    // The capture as it was taken: The build bound device globals only, and
    // KWin 6.8.2 advertises none.
    let summary = interpret(&load(KWIN_IDLE));
    let device = route(&summary, Function::Outputs, "kde_output_device");
    assert_eq!(device.state, Present);
    let said = route_text(&summary, "kde_output_device");
    assert!(
        said.contains("advertised: kde_output_device_registry_v2"),
        "{said}"
    );
    assert!(
        said.contains("was not bound by the build that took this capture"),
        "{said}"
    );
}

#[test]
fn a_kde_device_with_no_current_mode_is_a_finding_like_any_interface() {
    let summary = interpret(&kwin_with_its_devices(false));
    assert_eq!(
        route(&summary, Function::Outputs, "kde_output_device").state,
        Broken
    );
    assert_eq!(finding(&summary, "OUT-001").dissectors, [KDE_DEVICE]);
}

#[test]
fn the_kscreen_service_missing_on_kwin_is_how_kwin_is_built_and_no_problem() {
    let summary = interpret(&kwin_with_its_devices(true));
    let kscreen = route(&summary, Function::Outputs, "kscreen");
    assert_eq!(kscreen.state, Absent);
    let said = route_text(&summary, "kscreen");
    assert!(
        said.starts_with(
            "KWin describes outputs through kde_output_device_v2; the D-Bus service is not \
             present here"
        ),
        "{said}"
    );
    assert!(!said.contains("not there to be started"), "{said}");
    // No finding rests on the service's records or names its route.
    for raised in &summary.findings {
        assert!(
            !raised.dissectors.iter().any(|d| d == "kscreen"),
            "{}",
            raised.id
        );
        assert!(!raised.statement.contains("KScreen"), "{}", raised.id);
    }
    assert_eq!(function(&summary, Function::Outputs).state, Working);

    // A service the bus lists is idle and not absent, on KWin as anywhere.
    let mut idle = with_an_unowned_service(SWAY_STAGE5, KSCREEN_BUS, Some(true), None);
    for version in each_mut(&mut idle, "compositor-identity", "compositor_version") {
        set_field(version, "compositor", Native::Str("KWin".to_owned()));
    }
    let idle = interpret(&idle);
    assert_eq!(
        route(&idle, Function::Outputs, "kscreen").state,
        NotExamined
    );
    assert!(route_text(&idle, "kscreen").contains("D-Bus lists it as activatable"));

    // On a compositor that is not KWin the same record reads as before.
    let sway = interpret(&with_an_unowned_service(
        SWAY_STAGE5,
        KSCREEN_BUS,
        Some(false),
        None,
    ));
    assert!(!route_text(&sway, "kscreen").contains("KWin describes outputs"));
}

#[test]
fn a_registry_without_the_kde_device_interface_leaves_its_route_absent() {
    let summary = interpret(&load(SWAY_STAGE5));
    let device = route(&summary, Function::Outputs, "kde_output_device");
    assert_eq!(device.state, Absent);
    assert!(!ids(&summary).contains(&"OUT-002"));
}

/// `KWin` 6.5.6 and 6.8.2 with the outputs read, in the shape of the captures
/// of 2026-11-27: One device global for the output, and the output device
/// registry in the place of one.
const KWIN_DEVICE_GLOBALS: &str =
    include_str!("../../../tests/fixtures/captures/kde-device-globals.json");
const KWIN_DEVICE_REGISTRY: &str =
    include_str!("../../../tests/fixtures/captures/kde-device-registry.json");

#[test]
fn kwins_outputs_are_one_route_whichever_interface_they_were_read_through() {
    for (fixture, through, not_through) in [
        (
            KWIN_DEVICE_GLOBALS,
            "read through 1 kde_output_device_v2 global(s), one for each output",
            "read through kde_output_device_registry_v2",
        ),
        (
            KWIN_DEVICE_REGISTRY,
            "read through kde_output_device_registry_v2, which announced 1 \
             kde_output_device_v2 object(s), one for each output",
            "kde_output_device_v2 global(s)",
        ),
    ] {
        let summary = interpret(&load(fixture));
        let outputs = function(&summary, Function::Outputs);
        let devices: Vec<&Route> = outputs
            .routes
            .iter()
            .filter(|route| route.id == "kde_output_device")
            .collect();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].state, Working);
        let said = route_text(&summary, "kde_output_device");
        assert_eq!(said.matches("read through").count(), 1, "{said}");
        assert!(said.contains(through), "{said}");
        assert!(!said.contains(not_through), "{said}");
        assert!(
            said.contains("1 output(s) described with a current mode: Virtual-1"),
            "{said}"
        );

        // As text the route has one line, and the protocol that changes
        // outputs, which is another route, cannot be read as a second one.
        let text = function_text(outputs);
        assert_eq!(
            text.lines()
                .filter(|line| line.trim_start().starts_with("route: kde_output_"))
                .count(),
            1,
            "{text}"
        );
        assert_eq!(text.matches("KWin's description of each output").count(), 1);
        let management = route(&summary, Function::Outputs, "kde_output_management");
        assert_eq!(management.state, Present);
        assert!(
            management.name.starts_with("KWin's output management")
                && management.name.contains("kde_output_management_v2"),
            "{}",
            management.name
        );
    }
}

#[test]
fn every_route_is_listed_once_under_an_identifier_and_a_label_of_its_own() {
    for fixture in [
        SWAY,
        GNOME,
        KDE,
        NO_WAYLAND,
        KWIN_IDLE,
        KWIN_DEVICE_GLOBALS,
        KWIN_DEVICE_REGISTRY,
    ] {
        let summary = interpret(&load(fixture));
        let routes: Vec<&Route> = summary
            .functions
            .iter()
            .flat_map(|function| &function.routes)
            .collect();
        for (place, route) in routes.iter().enumerate() {
            for other in &routes[place + 1..] {
                assert_ne!(route.id, other.id);
                assert_ne!(route.name, other.name);
            }
            // The matrix and the comparison tell a route's row from a
            // function's by the identifier, so no route has a function's.
            assert!(
                summary
                    .functions
                    .iter()
                    .all(|function| function.function.key() != route.id),
                "{}",
                route.id
            );
        }
    }
}

/// A capture whose graph holds no sink, and whose default still names one.
fn without_the_audio_sink(fixture: &str) -> Capture {
    let mut capture = load(fixture);
    capture.records.retain(|r| {
        r.payload
            .at(&["info", "props", "media.class"])
            .and_then(Native::as_str)
            != Some("Audio/Sink")
    });
    capture
}

#[test]
fn audio_is_read_from_the_graph_and_from_nothing_else() {
    let silent = interpret(&without_the_audio_sink(SWAY_STAGE5));
    assert_eq!(
        route(&silent, Function::Audio, "pipewire_playback").state,
        Absent
    );
    assert!(ids(&silent).contains(&"AUDIO-001"));
    assert!(
        finding(&silent, "AUDIO-002")
            .statement
            .contains("holds no node of that name")
    );
    // The source is still there, so the machine is not without audio.
    assert_eq!(function(&silent, Function::Audio).state, Present);

    // A graph that could not be read says nothing about sound.
    let mut unread = load(SWAY_STAGE5);
    fall_short(
        &mut unread,
        "pipewire-graph",
        OutcomeStatus::Failed,
        "pw-dump exited with 1",
    );
    let summary = interpret(&unread);
    assert_eq!(function(&summary, Function::Audio).state, NotExamined);
    assert!(!ids(&summary).iter().any(|id| id.starts_with("AUDIO-")));
}

// ── The two audio streams ───────────────────────────────────────────────────

const MONITOR_STREAM: &str = "audio-monitor-stream";
const PLAY_STREAM: &str = "play-audio-marker";
const PLAYBACK: &str = "pipewire_playback";

/// A stream whose outcome is a failure: `PipeWire` was reached, and the stream
/// ended in its error state after the records up to there.
fn with_an_audio_stream_that_failed(fixture: &str, mechanism: &str) -> Capture {
    let mut capture = load(fixture);
    capture.records.retain(|r| {
        r.mechanism_id != mechanism
            || !matches!(
                r.member.as_str(),
                "buffer" | "buffer_written" | "marker_played" | "marker_detected" | "detector"
            )
    });
    let outcome = outcome_mut(&mut capture, mechanism);
    outcome.status = OutcomeStatus::Failed;
    outcome.detail = Some("the stream ended (stream_error): no target node available".to_owned());
    outcome.record_count = 0;
    capture
}

/// A stream on a monitor that ran its window out and was handed no buffer.
fn with_a_monitor_stream_that_delivered_nothing() -> Capture {
    let mut capture = load(AUDIO_STREAM);
    capture.records.retain(|r| {
        r.mechanism_id != MONITOR_STREAM
            || !matches!(r.member.as_str(), "buffer" | "marker_detected")
    });
    capture
}

/// The watcher's fixture, told to expect this many markers. It heard three.
fn with_markers_expected(expected: u32) -> Capture {
    let mut capture = load(AUDIO_STREAM);
    for record in each_mut(&mut capture, MONITOR_STREAM, "detector") {
        set_field(record, "expected", Native::U32(expected));
    }
    capture
}

#[test]
fn buffers_on_a_sinks_monitor_make_playback_work_with_no_graph_in_the_capture() {
    let summary = interpret(&load(AUDIO_STREAM));
    let playback = route(&summary, Function::Audio, PLAYBACK);
    assert_eq!(playback.state, Working);
    assert_eq!(function(&summary, Function::Audio).state, Working);
    assert!(!ids(&summary).iter().any(|id| id.starts_with("AUDIO-")));
    let said: Vec<&str> = playback
        .statements
        .iter()
        .map(|statement| statement.text.as_str())
        .collect();
    // The graph was not read, which is still said, and the stream is what
    // the state rests on.
    assert!(
        said.iter()
            .any(|text| text.contains("lists no `pipewire-graph` dissector"))
    );
    let delivered = playback
        .statements
        .iter()
        .find(|statement| {
            statement
                .text
                .contains("delivered 47 buffer(s), 48128 frames")
        })
        .unwrap();
    assert!(
        delivered
            .text
            .contains("node 48 (`alsa_output.pci-0000_00_1f.3.analog-stereo`)")
    );
    assert!(
        delivered
            .text
            .contains("F32_LE (283), 48000 Hz, 1 channel(s)")
    );
    assert_ne!(delivered.records.len(), 0);
    assert!(
        said.iter()
            .any(|text| text.contains("the marker was found 3 time(s)"))
    );
    // Recording was not looked at: The stream is on a sink.
    assert_eq!(
        route(&summary, Function::Audio, "pipewire_recording").state,
        NotExamined
    );
}

#[test]
fn a_monitor_stream_with_no_buffer_breaks_playback_and_says_how_far_it_came() {
    let summary = interpret(&with_a_monitor_stream_that_delivered_nothing());
    assert_eq!(route(&summary, Function::Audio, PLAYBACK).state, Broken);
    assert_eq!(function(&summary, Function::Audio).state, Broken);
    let silent = finding(&summary, "AUDIO-004");
    assert!(
        silent.statement.contains("no buffer arrived on it"),
        "{}",
        silent.statement
    );
    assert!(silent.statement.contains("[connecting, paused, streaming]"));
    assert_ne!(silent.records.len(), 0);
    assert!(!ids(&summary).contains(&"AUDIO-005"));
}

#[test]
fn fewer_markers_heard_than_expected_breaks_playback_and_as_many_does_not() {
    let short = interpret(&with_markers_expected(5));
    assert_eq!(route(&short, Function::Audio, PLAYBACK).state, Broken);
    let missed = finding(&short, "AUDIO-005");
    assert!(
        missed
            .statement
            .contains("told to expect 5 marker(s) and found 3"),
        "{}",
        missed.statement
    );
    // The detector's record and each marker's.
    assert_eq!(missed.records.len(), 4);

    // The fixture as written expects the three it heard, and one that names
    // no number expects none.
    for capture in [load(AUDIO_STREAM), with_markers_expected(2)] {
        let summary = interpret(&capture);
        assert_eq!(route(&summary, Function::Audio, PLAYBACK).state, Working);
        assert!(!ids(&summary).contains(&"AUDIO-005"));
    }
}

#[test]
fn a_marker_the_graph_took_makes_playback_work_and_says_what_it_does_not_show() {
    let summary = interpret(&load(AUDIO_PLAY));
    let playback = route(&summary, Function::Audio, PLAYBACK);
    assert_eq!(playback.state, Working);
    let played = playback
        .statements
        .iter()
        .find(|statement| statement.text.contains("the marker was played 3 time(s)"))
        .unwrap();
    assert!(
        played
            .text
            .contains("asked the stream for 33 buffer(s) and took 33792 frames")
    );
    assert!(
        played
            .text
            .contains("whether it was heard is in the capture of a stream")
    );
    // What says so is a driver, and the summary words it as one.
    assert!(!ids(&summary).iter().any(|id| id.starts_with("AUDIO-")));
}

#[test]
fn an_audio_stream_that_failed_breaks_playback_and_one_the_limit_ended_does_not() {
    for (fixture, mechanism, kind) in [
        (AUDIO_PLAY, PLAY_STREAM, "driver"),
        (AUDIO_STREAM, MONITOR_STREAM, "dissector"),
    ] {
        let failed = interpret(&with_an_audio_stream_that_failed(fixture, mechanism));
        assert_eq!(route(&failed, Function::Audio, PLAYBACK).state, Broken);
        let failure = finding(&failed, "AUDIO-003");
        assert!(failure.statement.contains("no target node available"));
        assert!(
            failure.statement.contains(&format!("`{mechanism}` {kind}")),
            "{}",
            failure.statement
        );

        // Not available is a session with no daemon to connect to, and a
        // run the command's limit ended says nothing about sound either.
        let mut absent = with_an_audio_stream_that_failed(fixture, mechanism);
        outcome_mut(&mut absent, mechanism).status = OutcomeStatus::NotAvailable;
        let summary = interpret(&absent);
        assert_ne!(route(&summary, Function::Audio, PLAYBACK).state, Broken);
        assert!(!ids(&summary).contains(&"AUDIO-003"));

        let mut ended = load(fixture);
        cut_short(&mut ended, mechanism, true);
        let summary = interpret(&ended);
        assert_ne!(route(&summary, Function::Audio, PLAYBACK).state, Broken);
        assert!(!ids(&summary).iter().any(|id| id.starts_with("AUDIO-")));
    }
}

#[test]
fn a_sink_in_its_error_state_stays_broken_whatever_a_stream_delivered() {
    // The graph's own record of a sink in error is not overruled by buffers.
    let mut capture = load(SWAY_STAGE5);
    let stream = load(AUDIO_STREAM);
    for record in capture.records.iter_mut().filter(|r| {
        r.payload
            .at(&["info", "props", "media.class"])
            .and_then(Native::as_str)
            == Some("Audio/Sink")
    }) {
        let Native::Map(fields) = &mut record.payload else {
            panic!("a node is a map");
        };
        let info = fields.iter_mut().find(|(key, _)| key == "info").unwrap();
        let Native::Map(info) = &mut info.1 else {
            panic!("a node's info is a map");
        };
        let state = info.iter_mut().find(|(key, _)| key == "state").unwrap();
        state.1 = Native::Str("error".to_owned());
    }
    capture.records.extend(stream.records);
    capture.dissectors.extend(stream.dissectors);
    assert_eq!(
        route(&interpret(&capture), Function::Audio, PLAYBACK).state,
        Broken
    );
}

// ── The remote desktop server interface ─────────────────────────────────────

const RD_AS_DRAFTED: &str =
    include_str!("../../../tests/fixtures/captures/remote-desktop-interface-as-drafted.json");
const RD_OTHER_REVISION: &str =
    include_str!("../../../tests/fixtures/captures/remote-desktop-interface-other-revision.json");
const RD_ABSENT: &str =
    include_str!("../../../tests/fixtures/captures/remote-desktop-interface-absent.json");

fn interface_line(summary: &HealthSummary) -> &AlsoLookedFor {
    assert_eq!(summary.also_looked_for.len(), 1);
    &summary.also_looked_for[0]
}

#[test]
fn the_remote_desktop_server_interface_is_one_line_that_is_present_absent_or_not_examined() {
    for (text, state) in [
        (RD_AS_DRAFTED, Present),
        // Another revision of the draft is the interface all the same.
        (RD_OTHER_REVISION, Present),
        (RD_ABSENT, Absent),
    ] {
        let summary = interpret(&load(text));
        let line = interface_line(&summary);
        assert_eq!(line.id, "remote_desktop_server_interface");
        assert_eq!(line.state, state);
        // The line rests on records, and names them.
        assert_eq!(line.statements.len(), 1);
        assert_ne!(line.statements[0].records.len(), 0);
    }
    // A capture that never looked says so, and says nothing else.
    for text in FIXTURES {
        let summary = interpret(&load(text));
        let line = interface_line(&summary);
        assert_eq!(line.state, NotExamined);
        assert!(
            line.statements[0]
                .text
                .contains("lists no `remote-desktop-interface` dissector")
        );
    }
}

#[test]
fn a_draft_interface_service_the_bus_could_start_is_not_examined() {
    let mut capture = load(RD_ABSENT);
    let name = each_mut(&mut capture, "remote-desktop-interface", "bus_name")
        .next()
        .unwrap();
    set_field(name, "activatable", Native::Bool(true));
    let summary = interpret(&capture);
    let line = interface_line(&summary);
    assert_eq!(line.state, NotExamined);
    assert!(
        line.statements[0]
            .text
            .contains("what it would export was not read"),
        "{}",
        line.statements[0].text
    );
    assert_ne!(line.statements[0].records.len(), 0);
}

#[test]
fn the_interface_line_decides_no_state_and_raises_no_finding() {
    // The same capture with and without the dissector's records reads the
    // same in every function, overall and in its findings.
    let with = load(RD_ABSENT);
    let mut without = with.clone();
    without.records.clear();
    without.dissectors.clear();
    let (a, b) = (interpret(&with), interpret(&without));
    assert_eq!(states(&a), states(&b));
    assert_eq!(a.overall.state, b.overall.state);
    assert_eq!(
        (
            a.overall.examined,
            a.overall.not_examined,
            a.overall.assumed
        ),
        (
            b.overall.examined,
            b.overall.not_examined,
            b.overall.assumed
        )
    );
    assert_eq!(ids(&a), ids(&b));
    assert!(!a.fails(true) || b.fails(true));

    // An absent interface is never a finding, and a present one neither.
    for text in [RD_ABSENT, RD_AS_DRAFTED, RD_OTHER_REVISION] {
        let summary = interpret(&load(text));
        assert!(
            !summary
                .findings
                .iter()
                .any(|f| f.statement.contains("RemoteDesktop1")),
            "{:?}",
            ids(&summary)
        );
    }
    let text = to_text(&interpret(&load(RD_ABSENT)));
    assert!(text.contains("Also looked for (no function's state, and no finding, rests on these)"));
    assert!(text.contains("a draft)  absent"));
}

#[test]
fn a_dissector_that_fell_short_leaves_the_interface_line_not_examined() {
    let mut capture = load(RD_AS_DRAFTED);
    for outcome in &mut capture.dissectors {
        outcome.status = OutcomeStatus::Failed;
        outcome.detail = Some("the session bus closed the connection".to_owned());
    }
    let summary = interpret(&capture);
    let line = interface_line(&summary);
    assert_eq!(line.state, NotExamined);
    assert!(line.statements[0].text.contains("failed"));
}

// ── A version command that answers with a JSON document ─────────────────────

#[test]
fn a_json_version_answer_is_stated_by_its_version_and_never_by_a_brace() {
    let answer = include_str!("../../../tests/fixtures/compositor-versions/swaymsg.json");
    let mut capture = load(SWAY);
    for version in each_mut(&mut capture, "compositor-identity", "compositor_version") {
        if version.field("command").and_then(Native::as_str) == Some("swaymsg -t get_version") {
            set_field(version, "raw_output", Native::Str(answer.to_owned()));
        }
    }
    let summary = interpret(&capture);
    let said: Vec<&str> = function(&summary, Function::CompositorAndProtocols)
        .statements
        .iter()
        .map(|s| s.text.as_str())
        .filter(|text| text.contains("` answered: "))
        .collect();
    assert_eq!(
        said,
        [
            "`swaymsg -t get_version` answered: 1.9",
            "`sway --version` answered: sway version 1.11"
        ]
    );

    // An answer cut off in the middle states no version, and the statement
    // says that in the place of its first line.
    for version in each_mut(&mut capture, "compositor-identity", "compositor_version") {
        set_field(
            version,
            "raw_output",
            Native::Str("{\n  \"human".to_owned()),
        );
    }
    let summary = interpret(&capture);
    let statements = &function(&summary, Function::CompositorAndProtocols).statements;
    assert!(statements.iter().any(|s| {
        s.text
            .contains("states no version in a form this build reads")
    }));
    assert!(!statements.iter().any(|s| s.text.ends_with('{')));
}

// ── A display configuration service that is started on demand ───────────────

fn route_text(summary: &HealthSummary, id: &str) -> String {
    route(summary, Function::Outputs, id)
        .statements
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn an_idle_display_service_is_not_examined_and_is_never_taken_for_another_desktop() {
    // As on KDE 6.5.6: Nobody owned the name, and the bus could start it.
    let idle = interpret(&with_an_unowned_service(
        SWAY_STAGE5,
        KSCREEN_BUS,
        Some(true),
        None,
    ));
    assert_eq!(
        route(&idle, Function::Outputs, "kscreen").state,
        NotExamined
    );
    let said = route_text(&idle, "kscreen");
    assert!(said.contains("D-Bus lists it as activatable"), "{said}");
    assert!(said.contains("normally started on demand"), "{said}");
    assert!(said.contains("`--wake-services`"), "{said}");
    assert!(!said.contains("not a KDE session"), "{said}");
    assert_ne!(
        route(&idle, Function::Outputs, "kscreen").statements[0]
            .records
            .len(),
        0
    );

    // A name the bus cannot start is a service that is not there.
    let none = interpret(&with_an_unowned_service(
        SWAY_STAGE5,
        KSCREEN_BUS,
        Some(false),
        None,
    ));
    assert_eq!(route(&none, Function::Outputs, "kscreen").state, Absent);
    let said = route_text(&none, "kscreen");
    assert!(said.contains("does not list it as activatable"), "{said}");
    assert!(!said.contains("not a KDE session"), "{said}");

    // What the bus could do was not read: Nothing is concluded.
    let unread = interpret(&with_an_unowned_service(
        SWAY_STAGE5,
        KSCREEN_BUS,
        None,
        None,
    ));
    assert_eq!(
        route(&unread, Function::Outputs, "kscreen").state,
        NotExamined
    );
}

/// A capture from a build that recorded only that the name had no owner and
/// supposed why.
fn stored_before_the_service_was_recorded(compositor: &str) -> Capture {
    let mut capture = load(SWAY_STAGE5);
    for version in each_mut(&mut capture, "compositor-identity", "compositor_version") {
        set_field(version, "compositor", Native::Str(compositor.to_owned()));
    }
    fall_short(
        &mut capture,
        "kscreen",
        OutcomeStatus::NotAvailable,
        "the bus name org.kde.KScreen has no owner: This is not a KDE session, or its display \
         configuration service is not running, and this command does not start it",
    );
    capture
}

#[test]
fn a_stored_capture_of_kwin_is_never_called_not_a_kde_session() {
    let kde = interpret(&stored_before_the_service_was_recorded("KWin"));
    let kscreen = route(&kde, Function::Outputs, "kscreen");
    assert_eq!(kscreen.state, NotExamined);
    let said = route_text(&kde, "kscreen");
    assert!(
        said.contains(
            "KWin describes outputs through kde_output_device_v2; the D-Bus service is not \
             present here"
        ),
        "{said}"
    );
    assert!(
        said.contains("does not hold whether D-Bus could start it"),
        "{said}"
    );
    assert!(!said.contains("not a KDE session"), "{said}");
    // It rests on the compositor's record and on the dissector's outcome.
    assert_ne!(kscreen.statements[0].records.len(), 0);
    assert_eq!(kscreen.statements[0].dissectors, ["kscreen"]);

    // On another compositor the stored outcome is all there is. It holds
    // that the name had no owner and not whether the bus could start it, so
    // the service is not called absent.
    let sway = interpret(&stored_before_the_service_was_recorded("Sway"));
    assert_eq!(
        route(&sway, Function::Outputs, "kscreen").state,
        NotExamined
    );
    assert!(
        route_text(&sway, "kscreen").contains("does not hold whether D-Bus could start"),
        "{}",
        route_text(&sway, "kscreen")
    );
}

#[test]
fn a_display_service_the_instrument_woke_says_so_with_how_long_it_took() {
    // The start failed on a name the bus lists: The route was exercised.
    let failed = interpret(&with_a_display_service_that_would_not_start());
    assert_eq!(route(&failed, Function::Outputs, "kscreen").state, Broken);
    let said = route_text(&failed, "kscreen");
    assert!(
        said.contains("asked D-Bus to start it (`--wake-services`)"),
        "{said}"
    );
    assert!(said.contains("that failed after 180.0 ms"), "{said}");
    assert!(said.contains("still has no owner"), "{said}");
    let finding = finding(&failed, "OUT-007");
    assert!(finding.statement.contains("the launcher exited"));
    assert_eq!(finding.records.len(), 3);

    // The same failure on a name the bus does not list says only that the
    // service is absent.
    let unlisted = interpret(&with_an_unowned_service(
        GNOME_STAGE5,
        KSCREEN_BUS,
        Some(false),
        Some(Err("the name is not activatable")),
    ));
    assert_eq!(route(&unlisted, Function::Outputs, "kscreen").state, Absent);
    assert!(!ids(&unlisted).contains(&"OUT-007"));

    // A start that worked: The capture's Mutter records, with the start put
    // before them, read as the service the instrument woke.
    let mut woken =
        with_an_unowned_service(GNOME_STAGE5, MUTTER_BUS, Some(true), Some(Ok("started")));
    let original = load(GNOME_STAGE5);
    let state = original
        .records
        .iter()
        .find(|r| r.mechanism_id == "mutter-display-config" && r.member == "current_state")
        .unwrap()
        .clone();
    let at = woken
        .records
        .iter()
        .rposition(|r| r.mechanism_id == "mutter-display-config")
        .unwrap();
    woken.records.insert(at + 1, state);
    let outcome = outcome_mut(&mut woken, "mutter-display-config");
    outcome.status = OutcomeStatus::Ran;
    outcome.detail = None;
    let summary = interpret(&woken);
    assert_eq!(
        route(&summary, Function::Outputs, "mutter_display_config").state,
        Working
    );
    let said = route_text(&summary, "mutter_display_config");
    assert!(
        said.contains(
            "the instrument woke it by asking D-Bus to start it (`--wake-services`), and D-Bus \
             answered `started` after 180.0 ms"
        ),
        "{said}"
    );
}

#[test]
fn the_flag_a_start_names_is_the_one_that_is_said() {
    let mut capture = load(NO_PORTAL);
    let at = capture
        .records
        .iter()
        .position(|r| r.mechanism_id == "portal" && r.member == "frontend")
        .unwrap();
    let mut activation = capture.records[at].clone();
    activation.member = "frontend_activation".to_owned();
    activation.payload = Native::Map(vec![
        (
            "requested_by".to_owned(),
            Native::Str("the instrument, because --wake-services was given".to_owned()),
        ),
        ("result".to_owned(), Native::Str("started".to_owned())),
    ]);
    assert_eq!(wake_flag(&activation), "--wake-services");
    capture.records.insert(at + 1, activation.clone());
    let said = to_text(&interpret(&capture));
    assert!(
        said.contains("asking D-Bus to start it (`--wake-services`)"),
        "{said}"
    );

    // A record of a build before the second flag names the first.
    set_field(
        &mut activation,
        "requested_by",
        Native::Str("the instrument".to_owned()),
    );
    assert_eq!(wake_flag(&activation), "--wake-portal");
    set_field(
        &mut activation,
        "requested_by",
        Native::Str("the instrument, because --wake-portal was given".to_owned()),
    );
    assert_eq!(wake_flag(&activation), "--wake-portal");
}

// ── Output changes on GNOME and on KWin ─────────────────────────────────────

const SET_MUTTER: &str = "set-mutter-display-config";
const SET_KDE: &str = "set-kde-output";

#[test]
fn a_change_through_mutter_is_read_under_mutters_route_in_mutters_words() {
    let summary = interpret(&load(GNOME_OUTPUT_SET));
    let mutter = route(&summary, Function::Outputs, "mutter_display_config");
    assert_eq!(mutter.state, Working);
    assert!(mutter.name.contains("read and change"), "{}", mutter.name);
    let said: Vec<&str> = mutter.statements.iter().map(|s| s.text.as_str()).collect();
    assert!(
        said.contains(&"a configuration was tested, applied and answered with `returned`"),
        "{said:?}"
    );
    assert_eq!(function(&summary, Function::Outputs).state, Working);
    assert!(!ids(&summary).iter().any(|id| id.starts_with("OUT-")));
    // The driver is a driver, and its records are not a dissector's.
    assert_eq!(kind_of(SET_MUTTER), "driver");

    // Verified and refused: Mutter is there and said no, with its own words.
    let mut refused = load(GNOME_OUTPUT_SET);
    for record in each_mut(&mut refused, SET_MUTTER, "configuration.returned") {
        if record.field("configuration").and_then(Native::as_u64) == Some(0) {
            record.member = "configuration.error".to_owned();
            if let Native::Map(fields) = &mut record.payload {
                fields.push((
                    "error".to_owned(),
                    Native::Map(vec![
                        (
                            "name".to_owned(),
                            Native::Str("org.freedesktop.DBus.Error.InvalidArgs".to_owned()),
                        ),
                        (
                            "message".to_owned(),
                            Native::Str("Scale 1.5 not valid for resolution 1280x800".to_owned()),
                        ),
                    ]),
                ));
            }
        }
    }
    refused.records.retain(|r| {
        r.mechanism_id != SET_MUTTER
            || !(r.member == "apply" || r.member == "monitors_changed")
                && r.field("configuration").and_then(Native::as_u64) != Some(1)
                && r.field("configuration").and_then(Native::as_u64) != Some(2)
    });
    let summary = interpret(&refused);
    let statement = &finding(&summary, "OUT-005").statement;
    assert!(
        statement.contains("`error` (org.freedesktop.DBus.Error.InvalidArgs: Scale 1.5 not valid"),
        "{statement}"
    );
    assert_eq!(
        route(&summary, Function::Outputs, "mutter_display_config").state,
        Present
    );
}

fn with_a_mutter_that_declares_other_arguments() -> Capture {
    let mut capture = load(GNOME_OUTPUT_SET);
    let described = capture
        .records
        .iter()
        .position(|r| r.member == "interface_described")
        .unwrap();
    capture.records.truncate(described + 1);
    for record in each_mut(&mut capture, SET_MUTTER, "interface_described") {
        set_field(record, "as_expected", Native::Bool(false));
        set_field(
            record,
            "apply_monitors_config_in",
            Native::Map(vec![
                (
                    "declared".to_owned(),
                    Native::Str("uua(iidba(ssa{sv}))a{sv}".to_owned()),
                ),
                (
                    "expected".to_owned(),
                    Native::Str("uua(iiduba(ssa{sv}))a{sv}".to_owned()),
                ),
            ]),
        );
    }
    let count = capture.records.len();
    let outcome = outcome_mut(&mut capture, SET_MUTTER);
    outcome.status = OutcomeStatus::Refused;
    outcome.record_count = count;
    outcome.detail = Some(
        "org.gnome.Mutter.DisplayConfig does not declare GetCurrentState and \
         ApplyMonitorsConfig with the signatures this build was written to. Nothing was applied"
            .to_owned(),
    );
    capture
}

#[test]
fn a_mutter_that_declares_other_arguments_is_not_sent_a_configuration() {
    let summary = interpret(&with_a_mutter_that_declares_other_arguments());
    let differs = finding(&summary, "OUT-008");
    assert_eq!(differs.severity, Severity::Notice);
    assert!(
        differs.statement.contains("`uua(iidba(ssa{sv}))a{sv}`")
            && differs.statement.contains("nothing was applied"),
        "{}",
        differs.statement
    );
    // Nothing was exercised and nothing failed.
    let mutter = route(&summary, Function::Outputs, "mutter_display_config");
    assert_ne!(mutter.state, Broken);
    assert!(!ids(&summary).contains(&"OUT-003"));
}

#[test]
fn a_change_through_kwin_is_applied_untested_and_says_so() {
    let summary = interpret(&load(KDE_OUTPUT_SET));
    let management = route(&summary, Function::Outputs, "kde_output_management");
    assert!(management.has_dissector);
    assert_eq!(management.state, Working);
    let said: Vec<&str> = management
        .statements
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        said.iter()
            .any(|text| text.contains("answered with `applied`")
                && text.contains("has no test, so none was made first")),
        "{said:?}"
    );
    assert!(!ids(&summary).iter().any(|id| id.starts_with("OUT-")));
    assert_eq!(kind_of(SET_KDE), "driver");
}

fn with_a_kwin_that_refused_at_the_apply() -> Capture {
    let mut capture = load(KDE_OUTPUT_SET);
    let mut reason = None;
    for (index, record) in capture.records.iter_mut().enumerate() {
        if record.mechanism_id == SET_KDE
            && record.member == "configuration.applied"
            && record.field("configuration").and_then(Native::as_u64) == Some(0)
        {
            record.member = "configuration.failed".to_owned();
            reason = Some((index, record.clone()));
        }
    }
    // The reason comes before the answer, from version 12 of the protocol.
    let (index, mut why) = reason.unwrap();
    why.member = "configuration.failure_reason".to_owned();
    if let Native::Map(fields) = &mut why.payload {
        fields.push((
            "reason".to_owned(),
            Native::Str("the scale is not supported".to_owned()),
        ));
    }
    capture.records.insert(index, why);
    capture
}

#[test]
fn a_refusal_at_kwins_apply_is_a_refusal_and_not_a_failed_change() {
    let summary = interpret(&with_a_kwin_that_refused_at_the_apply());
    let refused = finding(&summary, "OUT-009");
    assert_eq!(refused.severity, Severity::Notice);
    assert!(
        refused
            .statement
            .contains("answered with `failed` (the scale is not supported)"),
        "{}",
        refused.statement
    );
    assert!(!ids(&summary).contains(&"OUT-003"));
    assert_eq!(
        route(&summary, Function::Outputs, "kde_output_management").state,
        Present
    );
}

#[test]
fn an_output_not_put_back_is_the_same_finding_on_every_route() {
    for (fixture, mechanism) in [(GNOME_OUTPUT_SET, SET_MUTTER), (KDE_OUTPUT_SET, SET_KDE)] {
        let mut capture = load(fixture);
        for record in each_mut(&mut capture, mechanism, "state_after") {
            set_field(record, "restored", Native::Bool(false));
        }
        let summary = interpret(&capture);
        assert!(ids(&summary).contains(&"OUT-004"), "{mechanism}");
        assert_eq!(
            function(&summary, Function::Outputs).state,
            Broken,
            "{mechanism}"
        );
    }
}

// ── Virtual monitors and restore tokens ─────────────────────────────────────

#[test]
fn a_virtual_monitor_that_was_given_is_said_with_the_output_that_appeared_for_it() {
    let summary = interpret(&load(VIRTUAL));
    let cast = route(&summary, Function::Capture, "screen_cast_portal");
    let said: Vec<&str> = cast.statements.iter().map(|s| s.text.as_str()).collect();
    assert!(
        said.iter()
            .any(|text| text.contains("answered with a stream of the source type `virtual`")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|text| text
            .contains("1 wl_output global(s) were there before the session, and 1 appeared")
            && text.contains("Meta-0")),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|text| text.contains("was gone once the session was closed")),
        "{said:?}"
    );
    // The first run sent no token and was given one, which is no finding.
    assert!(
        said.iter()
            .any(|text| text.contains("no restore token was sent")),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|text| text.contains("persist mode `until_revoked`")
                && text.contains("is in the file named with --restore-token")),
        "{said:?}"
    );
    for id in ["CAP-010", "CAP-011", "PORTAL-009", "PORTAL-010"] {
        assert!(!ids(&summary).contains(&id), "{id}");
    }
}

fn with_a_monitor_given_for_a_virtual_one() -> Capture {
    let mut capture = load(VIRTUAL);
    for record in each_mut(&mut capture, CAST, "stream") {
        set_field(
            record,
            "source_type",
            Native::bitmask(1, &[(1, "monitor"), (2, "window"), (4, "virtual")]),
        );
    }
    capture.records.retain(|r| {
        !matches!(
            r.member.as_str(),
            "output_appeared" | "output_described" | "output_removed"
        )
    });
    for record in each_mut(&mut capture, CAST, "output_watch_end") {
        set_field(record, "appeared", Native::List(Vec::new()));
        set_field(record, "removed", Native::List(Vec::new()));
    }
    capture
}

fn with_a_virtual_output_left_behind() -> Capture {
    let mut capture = load(VIRTUAL);
    capture.records.retain(|r| r.member != "output_removed");
    for record in each_mut(&mut capture, CAST, "output_watch_end") {
        set_field(record, "removed", Native::List(Vec::new()));
        set_field(
            record,
            "remaining",
            Native::List(vec![Native::Map(vec![
                ("global".to_owned(), Native::U32(71)),
                ("name".to_owned(), Native::Str("Meta-0".to_owned())),
            ])]),
        );
        set_field(record, "waited_after_close_ms", Native::U64(3_000));
    }
    capture
}

#[test]
fn a_virtual_monitor_that_was_not_given_or_not_taken_away_is_a_finding() {
    let summary = interpret(&with_a_monitor_given_for_a_virtual_one());
    let none = finding(&summary, "CAP-010");
    assert_eq!(none.severity, Severity::Notice);
    assert!(
        none.statement
            .contains("of the source type(s) monitor, and none is `virtual`"),
        "{}",
        none.statement
    );
    assert_ne!(none.records, [] as [usize; 0]);
    assert!(!ids(&summary).contains(&"CAP-011"));

    let summary = interpret(&with_a_virtual_output_left_behind());
    let left = finding(&summary, "CAP-011");
    assert_eq!(left.severity, Severity::Problem);
    assert!(
        left.statement.contains("3000 ms later") && left.statement.contains("Meta-0"),
        "{}",
        left.statement
    );
    assert!(!ids(&summary).contains(&"CAP-010"));
}

/// The restored run, with its `Start` made to take `start_ns`.
fn with_a_token_the_portal_did_not_take(start_ns: u64) -> Capture {
    let mut capture = load(VIRTUAL_RESTORED);
    for record in each_mut(&mut capture, CAST, "portal_start") {
        let began = record.stamp("phase_start").unwrap().value_ns;
        for stamp in &mut record.stamps {
            if stamp.role == "phase_end" {
                stamp.value_ns = began + start_ns;
            }
        }
    }
    capture
}

#[test]
fn a_token_is_judged_by_how_long_start_took_and_the_judgment_says_it_is_assumed() {
    let summary = interpret(&load(VIRTUAL_RESTORED));
    let accepted = finding(&summary, "PORTAL-010");
    assert_eq!(accepted.severity, Severity::Info);
    assert!(
        accepted
            .statement
            .contains("after 212.0 ms: No dialog was shown")
            && accepted.statement.contains("assumption of this tool"),
        "{}",
        accepted.statement
    );
    assert!(!ids(&summary).contains(&"PORTAL-009"));
    // A new token came in the place of the one that was spent.
    let cast = route(&summary, Function::Capture, "screen_cast_portal");
    assert!(
        cast.statements
            .iter()
            .any(|s| s.text.contains("Start answered with a restore token")),
    );

    let summary = interpret(&with_a_token_the_portal_did_not_take(6_000_000_000));
    let refused = finding(&summary, "PORTAL-009");
    assert_eq!(refused.severity, Severity::Notice);
    assert!(
        refused.statement.contains("as long as a person takes")
            && refused.statement.contains("assumption of this tool"),
        "{}",
        refused.statement
    );
    assert!(!ids(&summary).contains(&"PORTAL-010"));
    // The line is one second, and is the same line for both findings.
    let at =
        |ns| ids(&interpret(&with_a_token_the_portal_did_not_take(ns))).contains(&"PORTAL-010");
    assert!(at(999_999_999));
    assert!(!at(1_000_000_000));

    // A dialog nobody answered needs no threshold to be called one.
    let mut unanswered = with_a_token_the_portal_did_not_take(120_000_000_000);
    let start = unanswered
        .records
        .iter()
        .position(|r| r.member == "portal_start")
        .unwrap();
    let mut fault = unanswered.records[start].clone();
    fault.member = "session_fault".to_owned();
    fault.payload = Native::Map(vec![(
        "kind".to_owned(),
        Native::Str("timed_out".to_owned()),
    )]);
    unanswered.records.truncate(start + 1);
    unanswered.records.push(fault);
    let count = unanswered.records.len();
    let outcome = outcome_mut(&mut unanswered, CAST);
    outcome.status = OutcomeStatus::TimedOut;
    outcome.record_count = count;
    outcome.detail = Some("the permission dialog was not answered within 120 seconds".to_owned());
    let summary = interpret(&unanswered);
    let waited = finding(&summary, "PORTAL-009");
    assert!(
        waited.statement.contains("a dialog waited for somebody")
            && !waited.statement.contains("assumption"),
        "{}",
        waited.statement
    );
}

// ── Long runs ───────────────────────────────────────────────────────────────

const SOAK_IDLE: &str = include_str!("../../../tests/fixtures/captures/soak-sway-idle.jsonl");
const SOAK_LOADED: &str = include_str!("../../../tests/fixtures/captures/soak-sway-loaded.jsonl");
const SOAK_CAPPED: &str = include_str!("../../../tests/fixtures/captures/soak-sway-capped.jsonl");
const SOAK_KILLED: &str = include_str!("../../../tests/fixtures/captures/soak-sway-killed.jsonl");
const SOAK_LOCKED: &str = include_str!("../../../tests/fixtures/captures/soak-sway-locked.jsonl");
const REMOTE_SHELL: &str =
    include_str!("../../../tests/fixtures/captures/kwin-watch-from-remote-shell.json");
const SESSION_INHIBIT: &str =
    include_str!("../../../tests/fixtures/captures/sway-session-inhibit.json");
const LOAD_CPU: &str = include_str!("../../../tests/fixtures/captures/sway-load-cpu.json");
/// A long run through the portal route, each buffer a linear DMA-BUF read
/// through the helper crate.
const SOAK_PORTAL: &str = include_str!("../../../tests/fixtures/captures/soak-gnome-portal.jsonl");

#[test]
fn a_long_run_through_the_portal_route_is_read_like_any_capture_of_that_route() {
    let capture = load(SOAK_PORTAL);
    let note = capture.stream.as_ref().unwrap();
    assert!(note.closed);
    assert_eq!(note.asked.command, "capture observe");
    // The session's records come before the stream's, as they are handed
    // over: The remote, what is read, and then the stream being connected.
    let members: Vec<&str> = capture
        .records
        .iter()
        .filter(|r| r.mechanism_id == CAST)
        .map(|r| r.member.as_str())
        .collect();
    let at = |member: &str| members.iter().position(|m| *m == member).unwrap();
    assert!(at("portal_start") < at("pipewire_remote"));
    assert!(at("pipewire_remote") < at("pixel_reading"));
    assert!(at("pixel_reading") < at("stream_connect"));
    // Each buffer is followed by what was read of it, in its batch.
    let buffers: Vec<usize> = capture
        .records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.mechanism_id == CAST && r.member == "buffer")
        .map(|(index, _)| index)
        .collect();
    assert_eq!(buffers.len(), 236);
    for index in buffers {
        let read = &capture.records[index + 1];
        assert_eq!(read.member, "marker_read");
        assert_eq!(read.batch_ref, capture.records[index].batch_ref);
    }

    let summary = interpret(&capture);
    assert_eq!(
        route(&summary, Function::Capture, CAST_ROUTE).state,
        Working
    );
    assert!(
        !ids(&summary).iter().any(|id| id.starts_with("SOAK-")),
        "{:?}",
        ids(&summary)
    );
    // The header's cost was counted as the records were written.
    let cost = capture
        .instrument
        .as_ref()
        .and_then(|instrument| instrument.pixel_reading.as_ref())
        .unwrap();
    assert_eq!((cost.buffers_searched, cost.buffers_not_read), (236, 0));
}

#[test]
fn an_even_long_run_raises_nothing_and_its_route_works() {
    let capture = load(SOAK_IDLE);
    assert_eq!(capture.records.len(), 882);
    let note = capture.stream.as_ref().unwrap();
    assert!(note.closed);
    let summary = interpret(&capture);
    assert!(
        !ids(&summary).iter().any(|id| id.starts_with("SOAK-")),
        "{:?}",
        ids(&summary)
    );
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Working
    );
}

#[test]
fn a_stall_and_a_rate_that_fell_are_findings_and_decide_no_state() {
    let summary = interpret(&load(SOAK_LOADED));
    let stall = finding(&summary, "SOAK-001");
    assert!(stall.statement.contains("wlr_screencopy.ready_interval"));
    assert!(
        stall.statement.contains("1 of 314 lengths"),
        "{}",
        stall.statement
    );
    assert!(stall.statement.contains("3.000 s"), "{}", stall.statement);
    // It rests on the ready event that ended the long interval.
    assert_eq!(stall.records.len(), 1);
    let fell = finding(&summary, "SOAK-002");
    assert!(fell.statement.contains("40.0"), "{}", fell.statement);
    assert!(fell.statement.contains("20.0"), "{}", fell.statement);
    assert_eq!(fell.dissectors, ["wlr-screencopy"]);
    // The route delivered frames, and works.
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Working
    );
}

#[test]
fn a_capped_and_an_unclosed_stream_are_each_said_on_the_header() {
    let capped = interpret(&load(SOAK_CAPPED));
    let cap = finding(&capped, "SOAK-003");
    assert!(
        cap.statement.contains("size cap of 8192 bytes"),
        "{}",
        cap.statement
    );
    assert!(
        cap.statement.contains("asked to last 3600.0 s"),
        "{}",
        cap.statement
    );
    assert_eq!(cap.header, ["stream"]);
    assert!(!ids(&capped).contains(&"SOAK-004"));
    // Twenty frames are too few to call any of them a stall.
    assert!(!ids(&capped).contains(&"SOAK-001"));

    let capture = load(SOAK_KILLED);
    let note = capture.stream.as_ref().unwrap();
    assert!(!note.closed && note.torn_last_line);
    assert!(capture.dissectors.is_empty());
    let killed = interpret(&capture);
    let unclosed = finding(&killed, "SOAK-004");
    assert!(
        unclosed
            .statement
            .contains("no closing line after 25 records")
    );
    assert!(
        unclosed.statement.contains("torn"),
        "{}",
        unclosed.statement
    );
    assert_eq!(unclosed.header, ["stream"]);
}

#[test]
fn a_session_that_locked_during_a_run_is_said_and_the_stall_and_the_fall_are_put_to_it() {
    let capture = load(SOAK_LOCKED);
    let summary = interpret(&capture);
    assert_eq!(ids(&summary), ["SOAK-001", "SOAK-002", "SOAK-005"]);

    let away = finding(&summary, "SOAK-005");
    assert_eq!(away.severity, Severity::Notice);
    assert!(
        away.statement
            .contains("in 1 span(s) of the run: from +1:00."),
        "{}",
        away.statement
    );
    assert!(
        away.statement
            .contains("to the end of what was recorded: locked (LockedHint), idle (IdleHint), an output switched off"),
        "{}",
        away.statement
    );
    // It rests on the records of the watch that began and widened the span.
    assert!(!away.records.is_empty(), "{:?}", away.records);
    assert!(
        away.records
            .iter()
            .all(|index| capture.records[*index].mechanism_id == "session-state")
    );

    let stall = finding(&summary, "SOAK-001");
    assert!(
        stall
            .statement
            .contains("1 of the 1 reached into a span in which the session was locked or idle"),
        "{}",
        stall.statement
    );
    let fell = finding(&summary, "SOAK-002");
    assert!(
        fell.statement
            .contains("The session was locked or idle in the part of the run the rate fell in"),
        "{}",
        fell.statement
    );

    // The summary states the span, and the route that delivered frames
    // works all the same.
    let seen = summary.session_during_run.as_ref().unwrap();
    assert_eq!(seen.found_by.as_deref(), Some("display_session"));
    let said = to_text(&summary);
    // The fixture is of the build that made that run, whose watch wrote
    // `own_session`: It is read still, and worded as what it followed.
    assert!(
        said.contains(
            "Session: Followed during the run: The display session, 4 (type wayland), found by \
             the Display property of its user's object."
        ),
        "{said}"
    );
    assert_eq!(
        route(&summary, Function::Capture, "wlr_screencopy").state,
        Working
    );
    assert_eq!(kind_of("session-state"), "dissector");
}

/// The case of 2026-11-28: A command started from an SSH login on `KWin`.
/// The graphical session on seat0 is the one followed, its lock is in the
/// summary, and the SSH session is named as the instrument's own.
#[test]
fn a_watch_started_from_a_remote_shell_says_the_display_session_locked() {
    let capture = load(REMOTE_SHELL);
    let summary = interpret(&capture);
    assert_eq!(ids(&summary), ["SOAK-005"]);
    let locked = finding(&summary, "SOAK-005");
    assert!(
        locked.statement.contains(
            "The display session, 1 (type wayland, on seat0), found by the Display property \
             of its user's object, was locked"
        ),
        "{}",
        locked.statement
    );
    let seen = summary.session_during_run.as_ref().unwrap();
    assert_eq!(seen.found_by.as_deref(), Some("display_session"));
    assert_eq!(seen.away.len(), 1);
    assert_eq!(
        seen.instrument_session
            .as_ref()
            .and_then(|own| own.kind.as_deref()),
        Some("tty")
    );
    let said = to_text(&summary);
    assert!(
        said.contains("The instrument ran in another session, 7 (type tty, on no seat, remote)"),
        "{said}"
    );
    assert!(!said.contains("never said to be locked"), "{said}");
    // The two records of the instrument's own session are of the watch, and
    // none is among the records the span rests on.
    let own: Vec<usize> = capture
        .records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.member == "instrument_session")
        .map(|(index, _)| index)
        .collect();
    assert_eq!(own.len(), 2);
    assert!(own.iter().all(|index| !locked.records.contains(index)));
}

#[test]
fn a_capture_with_no_watch_of_its_session_says_nothing_of_it() {
    let summary = interpret(&load(SOAK_LOADED));
    assert!(summary.session_during_run.is_none());
    assert!(!to_text(&summary).contains("Session:"));
    let stall = finding(&summary, "SOAK-001");
    assert!(!stall.statement.contains("locked"), "{}", stall.statement);
}

#[test]
fn a_session_that_locked_while_an_inhibitor_was_held_raises_its_own_finding() {
    let capture = load(SESSION_INHIBIT);
    let summary = interpret(&capture);
    assert_eq!(ids(&summary), ["SOAK-005", "SOAK-006"]);
    let despite = finding(&summary, "SOAK-006");
    assert!(
        despite
            .statement
            .contains("the idle inhibitor through logind was held"),
        "{}",
        despite.statement
    );
    assert!(
        despite.statement.contains("from +5:00."),
        "{}",
        despite.statement
    );
    // The record of the lock that was given, and the record that began the span.
    assert_eq!(despite.records.len(), 2);
    assert_eq!(capture.records[despite.records[0]].member, "inhibitor");
    assert_eq!(
        capture.records[despite.records[1]].mechanism_id,
        "session-state"
    );
    // The screen saver service was not there, and gave no lock to hold.
    let seen = summary.session_during_run.as_ref().unwrap();
    assert_eq!(seen.inhibitors.len(), 2);
    assert!(seen.inhibitors[0].held && !seen.inhibitors[1].held);
    assert_eq!(kind_of("inhibit-idle"), "driver");
    assert!(states(&summary).iter().all(|state| *state == NotExamined));
}

#[test]
fn missing_markers_in_a_locked_session_are_put_to_the_session() {
    use crate::lens::session_state::tests::{began, changed};
    let mut capture = load(CAPTURE_MARKERS);
    let (first, last) = (
        capture.records[0].instrument_arrival_ns,
        capture.records[capture.records.len() - 1].instrument_arrival_ns,
    );
    // The session is locked for the whole capture.
    capture.records.push(began(first.saturating_sub(10)));
    capture
        .records
        .push(changed("LockedHint", true, first.saturating_sub(5)));
    let locked = interpret(&capture);
    let missing = finding(&locked, "CAP-007");
    assert!(
        missing
            .statement
            .contains("step(s) over missing counters lie where the session was locked or idle"),
        "{}",
        missing.statement
    );
    let capture_function = function(&locked, Function::Capture);
    let read = capture_function
        .statements
        .iter()
        .chain(
            capture_function
                .routes
                .iter()
                .flat_map(|route| &route.statements),
        )
        .find(|statement| statement.text.contains("searched for a screen marker"))
        .unwrap();
    assert!(
        read.text.contains(
            "1 of the buffer(s) with no marker were read while the session was locked or idle"
        ),
        "{}",
        read.text
    );

    // A lock after the last buffer puts nothing to the session.
    let mut after = load(CAPTURE_MARKERS);
    after.records.push(began(last + 10));
    after.records.push(changed("LockedHint", true, last + 20));
    let unlocked = interpret(&after);
    assert!(
        !finding(&unlocked, "CAP-007").statement.contains("locked"),
        "{}",
        finding(&unlocked, "CAP-007").statement
    );
}

const INJECT_TOUCH: &str = include_str!("../../../tests/fixtures/captures/sway-inject-touch.json");
const INJECT_TOUCH_WLR: &str =
    include_str!("../../../tests/fixtures/captures/sway-inject-touch-wlr.json");

#[test]
fn a_touch_that_was_sent_makes_its_route_working_as_keys_do() {
    let capture = load(INJECT_TOUCH);
    let summary = interpret(&capture);
    assert!(summary.findings.is_empty(), "{:?}", ids(&summary));
    let kernel = route(&summary, Function::Input, "kernel_uinput");
    assert_eq!(kernel.state, Working);
    let sent = kernel
        .statements
        .iter()
        .find(|statement| statement.text.contains("steps of a `touch` action"))
        .unwrap();
    assert!(sent.text.starts_with("6 steps"), "{}", sent.text);
    assert_eq!(sent.records.len(), 6);
    assert!(
        sent.records
            .iter()
            .all(|index| capture.records[*index].member.starts_with("touch_"))
    );
}

/// The stored drag as the libei route would have recorded it on a device
/// whose regions leave a gap: The finger goes down in a region, and two of
/// its motions are sent to a place in none.
fn with_a_touch_sent_to_no_region() -> Capture {
    let mut capture = load(INJECT_TOUCH);
    let mut seen = 0;
    for record in &mut capture.records {
        if record.member != "touch_down" && record.member != "touch_motion" {
            continue;
        }
        seen += 1;
        if let Native::Map(fields) = &mut record.payload {
            fields.push(("in_region".to_owned(), Native::Bool(seen == 1 || seen > 3)));
        }
    }
    capture
}

#[test]
fn a_touch_sent_to_no_region_of_its_device_is_a_notice_and_decides_no_state() {
    let capture = with_a_touch_sent_to_no_region();
    let summary = interpret(&capture);
    assert_eq!(ids(&summary), ["INPUT-013"]);
    let outside = finding(&summary, "INPUT-013");
    assert_eq!(outside.severity, Severity::Notice);
    assert!(
        outside
            .statement
            .contains("sent 2 of 5 touch positions to a place in no region"),
        "{}",
        outside.statement
    );
    // It rests on the two steps, and the route is working as it was.
    assert_eq!(outside.records.len(), 2);
    assert!(
        outside
            .records
            .iter()
            .all(|index| capture.records[*index].member == "touch_motion")
    );
    assert_eq!(
        route(&summary, Function::Input, "kernel_uinput").state,
        Working
    );
    // A capture whose steps say nothing of regions, and one whose steps are
    // all in one, raise nothing.
    assert!(interpret(&load(INJECT_TOUCH)).findings.is_empty());
    let mut inside = load(INJECT_TOUCH);
    for record in &mut inside.records {
        if let (true, Native::Map(fields)) = (record.member == "touch_down", &mut record.payload) {
            fields.push(("in_region".to_owned(), Native::Bool(true)));
        }
    }
    assert!(interpret(&inside).findings.is_empty());
}

#[test]
fn a_touch_through_a_route_that_has_none_is_a_finding_and_decides_no_state() {
    let capture = load(INJECT_TOUCH_WLR);
    let summary = interpret(&capture);
    assert_eq!(ids(&summary), ["INPUT-012"]);
    let none = finding(&summary, "INPUT-012");
    assert_eq!(none.severity, Severity::Notice);
    assert!(
        none.statement
            .contains("`inject-wlr` was asked for a touch and sent none"),
        "{}",
        none.statement
    );
    assert!(
        none.statement.contains("no touch protocol"),
        "{}",
        none.statement
    );
    // It rests on the action that was asked for.
    assert_eq!(none.records.len(), 1);
    assert_eq!(capture.records[none.records[0]].member, "action");
    // The route is not called absent for it: Keys and the pointer go
    // through it where the compositor has its protocols, which this capture
    // did not look at.
    let wlr = route(&summary, Function::Input, "wlr_virtual_input");
    assert_eq!(wlr.state, NotExamined);
    assert!(!ids(&summary).contains(&"INPUT-005"));
}

#[test]
fn each_input_route_says_what_it_has_for_touch() {
    // A wlroots desktop: Both virtual device protocols, a uinput node, and a
    // portal with no RemoteDesktop.
    let sway = interpret(&load(SWAY));
    let said = |summary: &HealthSummary, id: &str| -> Vec<String> {
        route(summary, Function::Input, id)
            .statements
            .iter()
            .filter(|statement| statement.text.starts_with("touch:"))
            .map(|statement| statement.text.clone())
            .collect()
    };
    let wlr = said(&sway, "wlr_virtual_input");
    assert_eq!(wlr.len(), 1, "{wlr:?}");
    assert!(wlr[0].contains("None through this route"), "{}", wlr[0]);

    // GNOME: The portal lists the touchscreen among its device types.
    let gnome = interpret(&load(GNOME));
    let libei = said(&gnome, "libei_portal");
    assert_eq!(libei.len(), 1, "{libei:?}");
    assert!(
        libei[0].contains("lists the touchscreen") && libei[0].contains("AvailableDeviceTypes 7"),
        "{}",
        libei[0]
    );
    // Its compositor has neither wlroots protocol, so that route says
    // nothing of touch.
    assert_eq!(said(&gnome, "wlr_virtual_input"), Vec::<String>::new());

    // A portal that lists the keyboard and the pointer only.
    let mut narrow = load(GNOME);
    for record in &mut narrow.records {
        let Native::Map(fields) = &mut record.payload else {
            continue;
        };
        for (key, value) in fields.iter_mut() {
            if key != "properties" {
                continue;
            }
            if let Native::Map(properties) = value {
                for (name, held) in properties.iter_mut() {
                    if name == "AvailableDeviceTypes" {
                        *held = Native::U32(3);
                    }
                }
            }
        }
    }
    let narrowed = said(&interpret(&narrow), "libei_portal");
    assert!(
        narrowed[0].contains("does not list the touchscreen"),
        "{}",
        narrowed[0]
    );
}

#[test]
fn a_load_is_a_driver_and_its_capture_examines_no_function() {
    let capture = load(LOAD_CPU);
    let summary = interpret(&capture);
    assert!(states(&summary).iter().all(|state| *state == NotExamined));
    assert!(summary.findings.is_empty(), "{:?}", ids(&summary));
    assert_eq!(kind_of("load-cpu"), "driver");
    assert_eq!(kind_of("load-memory"), "driver");
    assert_eq!(kind_of("machine-state"), "dissector");
}

// ── A window and its cursor ─────────────────────────────────────────────────

const WINDOW_CAPTURE: &str =
    include_str!("../../../tests/fixtures/captures/cosmic-window-capture.json");

#[test]
fn a_window_capture_works_by_its_frames_and_says_which_window_and_what_the_cursor_gave() {
    let capture = load(WINDOW_CAPTURE);
    let summary = interpret(&capture);
    let by_protocol = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_eq!(by_protocol.state, Working);
    let said: Vec<&str> = by_protocol
        .statements
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        said.iter().any(|s| s.contains("12 of 12 requested frames")),
        "{said:?}"
    );
    let window = by_protocol
        .statements
        .iter()
        .find(|s| s.text.contains("are of a window"))
        .unwrap();
    assert!(window.text.contains("the one of 3"), "{}", window.text);
    assert!(
        window.text.contains("`dsido-screen-animate`"),
        "{}",
        window.text
    );
    assert!(window.text.contains("`8d03b7f1`"), "{}", window.text);
    assert_eq!(window.records.len(), 1);
    let cursor = by_protocol
        .statements
        .iter()
        .find(|s| s.text.contains("cursor's own session"))
        .unwrap();
    assert!(
        cursor
            .text
            .contains("9 position, 2 hotspot, 1 enter and 1 leave event(s), and 38 of 39 frames"),
        "{}",
        cursor.text
    );
    // What the frames' images say is counted, and the behavior they fit is
    // named as a reading of those counts.
    assert!(
        cursor.text.contains(
            "of 38 whose bytes were hashed, 36 held the same bytes as the frame before and 1 did \
             not"
        ),
        "{}",
        cursor.text
    );
    assert!(
        cursor
            .text
            .contains("fits a compositor that does not wait for the cursor's image to change"),
        "{}",
        cursor.text
    );
    assert!(summary.findings.is_empty(), "{:?}", ids(&summary));

    // The cursor's frames are no frames of the source: The same capture
    // with the source's frames taken out has asked for none.
    let timing = crate::lens::frame_timing::summarize(
        &capture.records,
        &crate::lens::frame_timing::EXT_IMAGE_COPY,
    );
    assert_eq!((timing.frames_requested, timing.frames_ready), (12, 12));
    let of_cursor = timing.cursor.unwrap();
    assert!(of_cursor.session_opened);
    assert_eq!(of_cursor.last_hotspot, Some((11, 11)));
    assert_eq!(of_cursor.frames.frames_requested, 39);
    assert_eq!(
        of_cursor.frames_fit,
        crate::lens::frame_timing::CursorFramesFit::AnsweredWithoutChange
    );
    assert_eq!(of_cursor.frames.buffer.as_ref().unwrap().format, "Argb8888");
    assert_eq!(timing.buffer.as_ref().unwrap().format, "Xrgb8888");
    let window = timing.window.unwrap();
    assert_eq!(window.asked_for.as_deref(), Some("dsido-screen-animate"));
    let listed = crate::lens::frame_timing::toplevels_listed(&capture.records);
    assert_eq!(listed.len(), 3);
    assert_eq!(listed[2].app_id.as_deref(), Some("org.example.Terminal"));
}

#[test]
fn a_cursor_session_that_was_not_opened_is_said_and_breaks_nothing() {
    let mut capture = load(WINDOW_CAPTURE);
    capture.records.retain(|r| {
        r.member != "create_cursor_session"
            && !r
                .member
                .starts_with(crate::lens::frame_timing::CURSOR_PREFIX)
    });
    let mut refused = capture.records[0].clone();
    refused.member = "cursor_session_not_opened".to_owned();
    refused.payload = Native::Map(vec![(
        "reason".to_owned(),
        Native::Str("the seat has no pointer".to_owned()),
    )]);
    capture.records.push(refused);
    let summary = interpret(&capture);
    let by_protocol = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_eq!(by_protocol.state, Working);
    assert!(by_protocol.statements.iter().any(|s| {
        s.text
            .contains("asked for and not opened (the seat has no pointer)")
    }),);
}

#[test]
fn an_output_capture_says_nothing_of_windows_or_cursors() {
    let summary = interpret(&load(SWAY));
    let by_protocol = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert!(
        !by_protocol
            .statements
            .iter()
            .any(|s| s.text.contains("window") || s.text.contains("cursor"))
    );
}

// ── Several outputs ─────────────────────────────────────────────────────────

const TWO_OUTPUTS: &str = include_str!("../../../tests/fixtures/captures/sway-two-outputs.json");

#[test]
fn frames_of_two_outputs_are_counted_for_each_and_one_output_gets_no_second_line() {
    let capture = load(TWO_OUTPUTS);
    let summary = interpret(&capture);
    let by_protocol = route(&summary, Function::Capture, "wlr_screencopy");
    assert_eq!(by_protocol.state, Working);
    let said: Vec<&str> = by_protocol
        .statements
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(
        said.contains(&"6 of 6 requested frames became ready"),
        "{said:?}"
    );
    assert!(
        said.contains(&"output DP-1: 3 of 3 requested frames became ready"),
        "{said:?}"
    );
    let second = by_protocol
        .statements
        .iter()
        .find(|s| s.text.starts_with("output HDMI-A-1"))
        .unwrap();
    assert_eq!(second.records.len(), 3);

    // The timing report has a line for each output beside the one of all.
    let timing =
        crate::lens::timing_report::report(&[("two".to_owned(), capture.clone())]).unwrap();
    let counts: Vec<(&str, usize)> = timing
        .durations
        .iter()
        .filter(|line| line.name.starts_with("wlr_screencopy.request_to_ready"))
        .map(|line| (line.name.as_str(), line.count))
        .collect();
    assert_eq!(
        counts,
        [
            ("wlr_screencopy.request_to_ready", 6),
            ("wlr_screencopy.request_to_ready[DP-1]", 3),
            ("wlr_screencopy.request_to_ready[HDMI-A-1]", 3),
        ]
    );

    // One output: Its frames are the frames, and nothing is said twice.
    let one = interpret(&load(SWAY));
    for id in ["wlr_screencopy", "ext_image_copy_capture"] {
        assert!(
            !route(&one, Function::Capture, id)
                .statements
                .iter()
                .any(|s| s.text.starts_with("output "))
        );
    }
    let timing = crate::lens::timing_report::report(&[("one".to_owned(), load(SWAY))]).unwrap();
    assert!(!timing.durations.iter().any(|line| line.name.contains('[')));
}

#[test]
fn an_output_that_delivered_no_frame_beside_one_that_did_is_in_plain_sight() {
    let mut capture = load(TWO_OUTPUTS);
    // The frames of the second output fail in the place of becoming ready.
    for record in &mut capture.records {
        if record.member == "ready" && record.batch_ref.is_some_and(|serial| serial >= 3) {
            record.member = "failed".to_owned();
        }
    }
    let summary = interpret(&capture);
    let by_protocol = route(&summary, Function::Capture, "wlr_screencopy");
    // The route delivered frames, so it works; what one output did is said.
    assert_eq!(by_protocol.state, Working);
    assert!(
        by_protocol
            .statements
            .iter()
            .any(|s| s.text == "output HDMI-A-1: 0 of 3 requested frames became ready (3 failed)"),
        "{:?}",
        by_protocol.statements
    );
}

/// The kind of buffer the instrument made is named on the route where the
/// capture's record of the buffer says it, on both Wayland capture routes,
/// and rests on that record. A capture whose record does not say is given no
/// such statement: The kind is never supplied from what a build is known to
/// have made.
#[test]
fn a_capture_route_names_the_kind_of_buffer_only_where_the_capture_says_it() {
    let said = |capture: &Capture, id: &str| -> Vec<Statement> {
        route(&interpret(capture), Function::Capture, id)
            .statements
            .iter()
            .filter(|statement| statement.text.contains("of the kind"))
            .cloned()
            .collect()
    };

    let window = load(WINDOW_CAPTURE);
    let ext = said(&window, "ext_image_copy_capture");
    assert_eq!(ext.len(), 1, "{ext:?}");
    assert_eq!(
        ext[0].text,
        "the instrument made the buffer the frames are copied into, of the kind `shm`: Xrgb8888, \
         640 by 360, stride 2560, 921600 bytes"
    );
    let [index] = ext[0].records[..] else {
        panic!("the statement rests on the one record of the buffer: {ext:?}");
    };
    assert_eq!(window.records[index].member, "create_buffer");
    // The cursor's buffer is its own stream's and is not the route's.
    assert!(!ext[0].text.contains("Argb8888"));

    let screencopy = said(&load(CAPTURE_MARKERS), "wlr_screencopy");
    assert_eq!(screencopy.len(), 1, "{screencopy:?}");
    assert!(
        screencopy[0].text.contains("of the kind `shm`: Xrgb8888"),
        "{}",
        screencopy[0].text
    );

    // Captures of a build from before the member: Frames became ready on
    // each route, and nothing is said of a buffer's kind.
    let sway = load(SWAY);
    assert_eq!(
        route(&interpret(&sway), Function::Capture, "wlr_screencopy").state,
        Working
    );
    assert!(said(&sway, "wlr_screencopy").is_empty());
    let mut earlier = load(WINDOW_CAPTURE);
    for record in &mut earlier.records {
        if let Native::Map(fields) = &mut record.payload {
            fields.retain(|(member, _)| member != "buffer_kind");
        }
    }
    assert_eq!(
        route(
            &interpret(&earlier),
            Function::Capture,
            "ext_image_copy_capture"
        )
        .state,
        Working
    );
    assert!(said(&earlier, "ext_image_copy_capture").is_empty());

    // A buffer made anew, as after a change of size, is counted, and a kind
    // this build does not make is named in the capture's own word.
    let mut remade = load(WINDOW_CAPTURE);
    let at = remade
        .records
        .iter()
        .position(|r| r.member == "create_buffer")
        .unwrap();
    let mut second = remade.records[at].clone();
    if let Native::Map(fields) = &mut second.payload {
        for (member, value) in fields.iter_mut() {
            if member == "buffer_kind" {
                *value = Native::Str("dmabuf".to_owned());
            }
        }
    }
    remade.records.push(second);
    let two = said(&remade, "ext_image_copy_capture");
    assert!(
        two[0].text.starts_with(
            "the instrument made 2 buffers one after the other for the frames to be copied into, \
             of the kind `shm`, `dmabuf`; the first: Xrgb8888"
        ),
        "{}",
        two[0].text
    );
    assert_eq!(two[0].records.len(), 2);
}

// ── DMA-BUF client buffers ──────────────────────────────────────────────────

const DMABUF_CAPTURE: &str =
    include_str!("../../../tests/fixtures/captures/cosmic-capture-dmabuf.json");
const DMABUF_REFUSED: &str =
    include_str!("../../../tests/fixtures/captures/cosmic-capture-dmabuf-refused.json");
const WALL_CLOCK: &str =
    include_str!("../../../tests/fixtures/captures/cosmic-capture-wall-clock.json");

/// Presentation times later than the arrival of their records are raised as
/// CAP-015 with their count and their records, and decide nothing: The route
/// that delivered the frames works. A capture whose times all came before
/// their records raises nothing of it.
#[test]
fn presentation_times_later_than_their_arrival_are_raised_and_decide_nothing() {
    let capture = load(WALL_CLOCK);
    let summary = interpret(&capture);
    let ext = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_eq!(ext.state, Working);
    let after = finding(&summary, "CAP-015");
    assert_eq!(after.records.len(), 5, "{after:?}");
    for index in &after.records {
        let record = &capture.records[*index];
        assert_eq!(record.member, "presentation_time");
        assert!(record.stamp("presentation").unwrap().value_ns > record.instrument_arrival_ns);
    }
    assert!(
        after
            .statement
            .starts_with("5 of 6 presentation time(s) of `ext-image-copy` are later"),
        "{}",
        after.statement
    );
    assert!(
        after
            .statement
            .contains(crate::timing::OneClock::NOT_AFTER_ARRIVAL)
    );
    assert_eq!(
        summary
            .findings
            .iter()
            .filter(|finding| finding.id == "CAP-015")
            .count(),
        1
    );
    for clean in [DMABUF_CAPTURE, SWAY] {
        assert!(!ids(&interpret(&load(clean))).contains(&"CAP-015"));
    }
}

/// A capture whose frames were copied into DMA-BUFs names the kind, the
/// format's DRM code, the modifier by its number and the render node, all
/// from the buffer's record, and its reading through the helper raises no
/// finding.
#[test]
fn a_route_whose_frames_went_into_dmabufs_names_the_buffer_by_its_modifier() {
    let capture = load(DMABUF_CAPTURE);
    let summary = interpret(&capture);
    let ext = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_eq!(ext.state, Working);
    let named: Vec<&Statement> = ext
        .statements
        .iter()
        .filter(|statement| statement.text.contains("of the kind"))
        .collect();
    assert_eq!(named.len(), 1, "{:?}", ext.statements);
    assert_eq!(
        named[0].text,
        "the instrument made the buffer the frames are copied into, of the kind `dmabuf`: \
         Xrgb8888 (DRM XR24), 1280 by 720, stride 5120, modifier 0x0 (DRM_FORMAT_MOD_LINEAR), \
         allocated on /dev/dri/renderD128"
    );
    let [index] = named[0].records[..] else {
        panic!("the statement rests on the buffer's record: {named:?}");
    };
    assert_eq!(capture.records[index].member, "create_buffer");
    let raised = ids(&summary);
    assert!(!raised.contains(&"CAP-014"), "{raised:?}");
    assert!(!raised.contains(&"CAP-012"), "{raised:?}");
}

/// The buffers of ext-image-copy read through libgbm's mapping are said to
/// have gone through it, and one libgbm refused to map raises CAP-012 and
/// decides nothing: The route works.
#[test]
fn a_dmabuf_libgbm_did_not_map_is_not_read_and_decides_nothing() {
    // The words of `marker_read::GBM_MAP_PATH`, which a build without the
    // capture feature does not have.
    let path = "libgbm map (gbm_bo_map), read-only";
    let capture = load(DMABUF_CAPTURE);
    let summary = interpret(&capture);
    let said: Vec<&str> = function(&summary, Function::Capture)
        .statements
        .iter()
        .map(|statement| statement.text.as_str())
        .collect();
    assert!(
        said.contains(
            &format!("8 buffer(s) of `ext-image-copy` went through the read path \"{path}\"")
                .as_str()
        ),
        "{said:?}"
    );

    let mut refused = load(DMABUF_CAPTURE);
    let reason = "libgbm did not map rows 0 to 720 of the buffer for reading (gbm_bo_map): \
                  Invalid argument (os error 22)";
    let read = refused
        .records
        .iter_mut()
        .find(|r| r.member == "marker_read")
        .unwrap();
    let Native::Map(fields) = &mut read.payload else {
        panic!("a reading is a map");
    };
    fields.retain(|(key, _)| key != "map_stride");
    for (key, value) in fields.iter_mut() {
        if key == "outcome" {
            *value = Native::Str("not_read".to_owned());
        }
    }
    fields.push(("reason".to_owned(), Native::Str(reason.to_owned())));
    let summary = interpret(&refused);
    let ext = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_eq!(ext.state, Working);
    let not_mapped = finding(&summary, "CAP-012");
    assert!(
        not_mapped.statement.contains(reason),
        "{}",
        not_mapped.statement
    );
    assert!(not_mapped.statement.contains("`ext-image-copy`"));
    assert_eq!(not_mapped.records.len(), 1);
}

/// A compositor that refused a DMA-BUF made to its own constraints breaks
/// the route under its own finding, which rests on the record of the buffer
/// not made, and not under the finding of a route that delivered no frame.
#[test]
fn a_dmabuf_the_compositor_refused_is_its_own_finding_and_breaks_the_route() {
    let capture = load(DMABUF_REFUSED);
    let summary = interpret(&capture);
    let ext = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_eq!(ext.state, Broken);
    let refused = finding(&summary, "CAP-014");
    let [index] = refused.records[..] else {
        panic!("the finding rests on the one record: {refused:?}");
    };
    assert_eq!(capture.records[index].member, "buffer_not_made");
    assert!(
        ext.statements
            .iter()
            .any(|statement| statement.text.starts_with(
                "the instrument made no buffer of the kind `dmabuf`; it ended at the step \
                          `compositor` (refused)"
            )),
        "{:?}",
        ext.statements
    );
    let raised = ids(&summary);
    assert!(!raised.contains(&"CAP-002"), "{raised:?}");

    // A buffer the instrument could not make on its own side breaks
    // nothing and raises nothing.
    let mut own_side = load(DMABUF_REFUSED);
    for record in &mut own_side.records {
        if let Native::Map(fields) = &mut record.payload {
            for (key, value) in fields.iter_mut() {
                if key == "step" {
                    *value = Native::Str("render_node".to_owned());
                }
            }
        }
    }
    let summary = interpret(&own_side);
    let ext = route(&summary, Function::Capture, "ext_image_copy_capture");
    assert_ne!(ext.state, Broken);
    assert!(!ids(&summary).contains(&"CAP-014"));
    // It was tried, though: The label says that, and not that nothing
    // looked, with the reason beside it.
    assert_eq!(ext.state, TriedFailed);
    assert_eq!(ext.state.label(), "tried and failed");
    assert_eq!(function(&summary, Function::Capture).state, TriedFailed);
    assert!(!summary.fails(true));
    let text = to_text(&summary);
    assert!(
        text.lines().any(|line| line
            .trim_start()
            .starts_with("route: ext-image-copy-capture-v1")
            && line.ends_with("tried and failed")),
        "{text}"
    );
    assert!(
        ext.statements
            .iter()
            .any(|statement| statement.text.contains("the step `render_node`")),
        "{:?}",
        ext.statements
    );
}

/// A capture of one command that opened a portal session lists no `portal`
/// dissector, and holds every call the session made to the portal. The portal
/// is then read from those calls, and not given as not looked at.
#[test]
fn a_portal_session_the_capture_holds_is_read_as_the_portal_working() {
    let capture = load(CAST_UNREAD);
    assert!(capture.dissector("portal").is_none());
    let summary = interpret(&capture);
    let portal = function(&summary, Function::Portal);
    assert_eq!(portal.state, Working);
    let called = portal
        .statements
        .iter()
        .find(|statement| statement.text.contains("answered 5 call(s)"))
        .unwrap_or_else(|| panic!("{:?}", portal.statements));
    assert!(called.text.contains("start "), "{}", called.text);
    assert!(
        called.text.contains("ScreenCast session"),
        "{}",
        called.text
    );
    for index in &called.records {
        assert!(capture.records[*index].member.starts_with("portal_"));
    }
    let version = portal
        .statements
        .iter()
        .find(|statement| statement.text == "ScreenCast is exported, version 5")
        .unwrap();
    assert_eq!(
        capture.records[version.records[0]].member,
        "screen_cast_version"
    );
    assert!(
        !to_text(&summary).contains("Portal                     not examined"),
        "{}",
        to_text(&summary)
    );
}

/// A session that ended in a fault shows the calls it made and the fault, and
/// is not read as the portal working.
#[test]
fn a_portal_session_that_ended_in_a_fault_is_not_called_working() {
    let mut capture = load(CAST_UNREAD);
    let at = capture.records.len();
    let mut fault = capture.records[at - 1].clone();
    fault.member = "session_fault".to_owned();
    fault.payload = Native::Map(vec![
        ("kind".to_owned(), Native::Str("failed".to_owned())),
        (
            "message".to_owned(),
            Native::Str("the portal refused the session".to_owned()),
        ),
    ]);
    capture.records.push(fault);
    let summary = interpret(&capture);
    let portal = function(&summary, Function::Portal);
    assert_eq!(portal.state, NotExamined);
    let said: Vec<&str> = portal
        .statements
        .iter()
        .map(|statement| statement.text.as_str())
        .collect();
    assert!(
        said.iter()
            .any(|text| text.contains("was called for 5 call(s)")),
        "{said:?}"
    );
    assert!(
        said.contains(
            &"the ScreenCast session ended in a fault (failed): the portal refused the session"
        ),
        "{said:?}"
    );
}

/// `--modifiers all` on a node that lists no modifier offers no DMA-BUF
/// format, and the summary says so on the route, with the record it rests on.
#[test]
fn modifiers_all_on_a_node_that_lists_none_is_said_on_the_route() {
    let mut capture = load(GNOME_CAST);
    for record in &mut capture.records {
        if record.member == "stream_connect" {
            record.payload = Native::Map(vec![(
                "modifiers".to_owned(),
                Native::Map(vec![
                    ("asked".to_owned(), Native::Str("all".to_owned())),
                    ("offered".to_owned(), Native::List(Vec::new())),
                    (
                        "note".to_owned(),
                        Native::Str("the node lists no modifier".to_owned()),
                    ),
                ]),
            )]);
        }
        if record.member == "node_param"
            && let Native::Map(fields) = &mut record.payload
        {
            fields.retain(|(key, _)| key != "modifiers");
        }
    }
    let summary = interpret(&capture);
    let cast = route(&summary, Function::Capture, "screen_cast_portal");
    let said = cast
        .statements
        .iter()
        .find(|statement| {
            statement
                .text
                .starts_with("--modifiers all found no modifier")
        })
        .unwrap_or_else(|| panic!("{:?}", cast.statements));
    assert!(
        said.text.ends_with(": the node lists no modifier"),
        "{}",
        said.text
    );
    assert_ne!(said.records, Vec::<usize>::new());
    for index in &said.records {
        assert!(matches!(
            capture.records[*index].member.as_str(),
            "stream_connect" | "node_param"
        ));
    }

    // A capture that did not ask for every modifier says nothing of it.
    let plain = interpret(&load(GNOME_CAST));
    let cast = route(&plain, Function::Capture, "screen_cast_portal");
    assert!(
        cast.statements
            .iter()
            .all(|statement| !statement.text.contains("--modifiers all"))
    );
}

/// What the stream was negotiated to is in the portal route's statements: The
/// format and the buffers, each `Format` the stream was handed and its
/// states, each on the records it rests on.
#[test]
fn the_portal_route_says_what_the_stream_negotiated_and_the_states_it_entered() {
    let capture = load(GNOME_CAST);
    let summary = interpret(&capture);
    let cast = route(&summary, Function::Capture, "screen_cast_portal");
    let said = |start: &str| -> &Statement {
        cast.statements
            .iter()
            .find(|statement| statement.text.starts_with(start))
            .unwrap_or_else(|| panic!("{start}: {:?}", cast.statements))
    };
    let negotiated = said("Negotiated: BGRx (DRM XR24");
    assert!(negotiated.text.contains("modifier 0x100000000000002"));
    assert!(
        negotiated
            .records
            .iter()
            .any(|index| capture.records[*index].member == "buffer")
    );
    assert!(
        negotiated
            .records
            .iter()
            .any(|index| capture.records[*index].member == "param_changed")
    );
    assert!(
        said("Buffer data: DmaBuf")
            .text
            .contains("1 plane(s) of a DMA-BUF")
    );
    let states = said("Stream states: connecting, paused, streaming");
    assert!(
        states
            .records
            .iter()
            .all(|index| capture.records[*index].member == "state_changed")
    );
    assert!(
        said("Formats the stream was handed: BGRx 2560x1440")
            .text
            .contains("renegotiated 0 time(s)")
    );
}

/// A screen cast capture with the record a hold of buffers ends with, as the
/// client writes it, after the last buffer.
fn cast_that_held_buffers(why: &str) -> Capture {
    let mut capture = load(GNOME_CAST);
    let mut record = capture
        .records
        .iter()
        .rfind(|r| r.member == "buffer")
        .unwrap()
        .clone();
    record.member = "buffers_released".to_owned();
    record.batch_ref = None;
    let number = |name: &str, value: u64| (name.to_owned(), Native::U64(value));
    record.payload = Native::Map(vec![
        number("held", 6),
        ("asked".to_owned(), Native::Str("all".to_owned())),
        number("hold_for_ms", 2000),
        number("held_for_ns", 2_003_000_000),
        number("none_arrived_for_ns", 1_950_000_000),
        number("returned_meanwhile", 0),
        ("why".to_owned(), Native::Str(why.to_owned())),
    ]);
    capture.records.push(record);
    capture
}

#[test]
fn buffers_the_consumer_held_are_said_on_the_portal_route_with_how_long_nothing_came() {
    let capture = cast_that_held_buffers("hold_time_over");
    let summary = interpret(&capture);
    let cast = route(&summary, Function::Capture, "screen_cast_portal");
    let said = cast
        .statements
        .iter()
        .find(|statement| {
            statement
                .text
                .starts_with("Buffers held: 6 (asked for all)")
        })
        .unwrap_or_else(|| panic!("{:?}", cast.statements));
    assert!(
        said.text.contains("kept 2003.0 ms, of the 2000 ms asked"),
        "{}",
        said.text
    );
    assert!(
        said.text.contains("given back when the time was up"),
        "{}",
        said.text
    );
    assert!(
        said.text
            .contains("none arrived to be held in the last 1950.0 ms"),
        "{}",
        said.text
    );
    let [index] = said.records[..] else {
        panic!("{:?}", said.records);
    };
    assert_eq!(capture.records[index].member, "buffers_released");
    // A read that ended before the time was up says that instead.
    let ended = interpret(&cast_that_held_buffers("read_ended"));
    let cast = route(&ended, Function::Capture, "screen_cast_portal");
    assert!(
        cast.statements
            .iter()
            .any(|s| s.text.contains("given back when the read ended"))
    );
    // A capture of a run that held nothing says nothing of it.
    let plain = interpret(&load(GNOME_CAST));
    let cast = route(&plain, Function::Capture, "screen_cast_portal");
    assert!(
        cast.statements
            .iter()
            .all(|s| !s.text.starts_with("Buffers held"))
    );
}
