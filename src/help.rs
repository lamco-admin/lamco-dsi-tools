//! This toolkit's side of the built-in help: What its commands are grouped
//! by, and a check of the texts a person reads against what the code does.
//!
//! The registry entry, the formatters and the `help` command are in
//! `help_core`, which a second toolkit mirrors and which names nothing of the
//! desktop. A program's module takes all of it from here, under the names it
//! always had.

use crate::help_core::{self, HelpCategory};
#[cfg(test)]
pub(crate) use crate::help_core::{all_command_names, command_help, parser_command_names};
pub(crate) use crate::help_core::{command_listing, command_table, print_help};

/// One command's entry in a program's registry.
pub(crate) type CommandDoc = help_core::CommandDoc<Category>;

/// One program's help data: Its name, its registry, and the text of `<bin> help`.
pub(crate) type HelpPages = help_core::HelpPages<Category>;

/// What the commands are grouped by. The order written here is the order
/// every listing groups in ([`HelpCategory::ORDER`]): What watches comes
/// first, by the layer of the desktop it reads, then what drives, then what
/// interprets a stored capture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Category {
    Portal,
    PipeWire,
    Compositor,
    Session,
    Input,
    Capture,
    Clipboard,
    Outputs,
    Audio,
    Load,
    Combined,
    Health,
    Timing,
    Compare,
    Bundle,
    Info,
}

impl HelpCategory for Category {
    const ORDER: &'static [Self] = &[
        Self::Portal,
        Self::PipeWire,
        Self::Compositor,
        Self::Session,
        Self::Input,
        Self::Capture,
        Self::Clipboard,
        Self::Outputs,
        Self::Audio,
        Self::Load,
        Self::Combined,
        Self::Health,
        Self::Timing,
        Self::Compare,
        Self::Bundle,
        Self::Info,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Portal => "XDG Desktop Portal",
            Self::PipeWire => "PipeWire",
            Self::Compositor => "Compositor and Wayland Protocols",
            Self::Session => "Login Session",
            Self::Input => "Input (libei, virtual devices, the kernel, InputCapture)",
            Self::Capture => {
                "Screen Capture (ext-image-copy-capture-v1, wlr-screencopy, ScreenCast portal)"
            }
            Self::Clipboard => {
                "Clipboard (ext-data-control-v1, wlr-data-control, Clipboard portal)"
            }
            Self::Outputs => {
                "Outputs (wl_output, xdg-output, wlr-output-management, kde_output_device_v2, Mutter \
                 and KScreen D-Bus)"
            }
            Self::Audio => "Audio (PipeWire)",
            Self::Load => "Machine Load (made and recorded by the tool)",
            Self::Combined => "Combined Observation",
            Self::Health => "Health and Findings",
            Self::Timing => "Timing",
            Self::Compare => "Comparison and Replay",
            Self::Bundle => "Redacted Copies (bug report bundle, publishable set)",
            Self::Info => "Info",
        }
    }
}

/// A check on the texts a person reads: The command help, the README and
/// the reference pages. None may say that a function or a route has no
/// dissector, or is never examined, once the code reads it. The help of
/// `dsitell health` said that of the clipboard, audio, the outputs and
/// kernel-level injection for two stages after each had its dissector.
#[cfg(test)]
pub(crate) mod outgrown {
    use crate::capture;
    use crate::lens::health::{self, HealthSummary};
    use crate::lens::replay::KNOWN_MECHANISMS;

    /// What a text may be about: A function of the health summary by its
    /// label, or a route by its identifier, with the words a text names it
    /// by and the mechanisms that read it.
    pub(crate) struct Subject {
        pub place: &'static str,
        pub terms: &'static [&'static str],
        pub mechanisms: &'static [&'static str],
    }

    const fn subject(
        place: &'static str,
        terms: &'static [&'static str],
        mechanisms: &'static [&'static str],
    ) -> Subject {
        Subject {
            place,
            terms,
            mechanisms,
        }
    }

    /// Every function and every route of the health summary. A test holds
    /// this list to the summary, so a new route is added here with it. A
    /// route with no mechanism is one the summary itself lists as having no
    /// dissector, and a text may say so of it by these words.
    pub(crate) const SUBJECTS: &[Subject] = &[
        subject("Session", &["logind"], &["logind"]),
        subject(
            "Compositor and protocols",
            &["compositor identity", "wayland registry"],
            &["compositor-identity", "wayland-registry"],
        ),
        subject("Portal", &["portal frontend"], &["portal"]),
        subject(
            "Capture",
            &["screen capture"],
            &["ext-image-copy", "wlr-screencopy", "portal-screencast"],
        ),
        subject(
            "Input",
            &["input function", "input routes", "injection"],
            &["eis", "inject-eis", "inject-wlr", "inject-kernel"],
        ),
        subject(
            "Clipboard",
            &["clipboard"],
            &["ext-data-control", "wlr-data-control", "portal-clipboard"],
        ),
        subject(
            "Audio",
            &["audio"],
            &[
                "pipewire-graph",
                "audio-monitor-stream",
                "play-audio-marker",
            ],
        ),
        subject(
            "Outputs",
            &["outputs"],
            &[
                "wayland-outputs",
                "wlr-output-management",
                "kde-output-device",
                "mutter-display-config",
                "kscreen",
            ],
        ),
        subject(
            "ext_image_copy_capture",
            &["ext-image-copy"],
            &["ext-image-copy"],
        ),
        subject("wlr_screencopy", &["screencopy"], &["wlr-screencopy"]),
        subject(
            "screen_cast_portal",
            &["screencast portal", "screen cast"],
            &["portal-screencast"],
        ),
        subject("libei_portal", &["libei"], &["eis", "inject-eis"]),
        subject(
            "wlr_virtual_input",
            &["virtual keyboard", "virtual pointer", "virtual input"],
            &["inject-wlr"],
        ),
        subject(
            "kernel_uinput",
            &["kernel", "uinput"],
            &["kernel-input", "inject-kernel"],
        ),
        subject(
            "input_capture_portal",
            &["inputcapture", "input capture"],
            &["input-capture"],
        ),
        subject(
            "ext_data_control",
            &["ext-data-control"],
            &["ext-data-control"],
        ),
        subject(
            "wlr_data_control",
            &["wlr-data-control"],
            &["wlr-data-control"],
        ),
        subject(
            "portal_clipboard",
            &["clipboard interface"],
            &["portal-clipboard"],
        ),
        subject(
            "pipewire_playback",
            &["sinks"],
            &[
                "pipewire-graph",
                "audio-monitor-stream",
                "play-audio-marker",
            ],
        ),
        subject(
            "pipewire_recording",
            &["pipewire sources"],
            &["pipewire-graph"],
        ),
        subject(
            "wl_output",
            &["wl_output", "xdg-output"],
            &["wayland-outputs"],
        ),
        subject(
            "wlr_output_management",
            &["wlr-output-management"],
            &["wlr-output-management", "set-wlr-output"],
        ),
        subject(
            "mutter_display_config",
            &["mutter"],
            &["mutter-display-config", "set-mutter-display-config"],
        ),
        subject("kscreen", &["kscreen"], &["kscreen"]),
        subject(
            "kde_output_device",
            &["kde_output_device", "kde-output-device"],
            &["kde-output-device"],
        ),
        subject(
            "kde_output_management",
            &[
                "kde-output-management",
                "kde_output_management",
                "kde's output management",
            ],
            &["set-kde-output"],
        ),
    ];

    /// The functions that have a route with no dissector, each with its
    /// routes: A sentence about such a route may name what stands beside it.
    fn beside_an_unread_route(summary: &HealthSummary) -> Vec<&'static str> {
        summary
            .functions
            .iter()
            .filter(|function| function.routes.iter().any(|route| !route.has_dissector))
            .flat_map(|function| {
                std::iter::once(function.name).chain(function.routes.iter().map(|r| r.id))
            })
            .collect()
    }

    /// The wordings that say a thing is not read by any dissector. "No
    /// dissector looked" and "lists no dissector" are about one capture and
    /// are not among them.
    const CLAIMS: &[&str] = &[
        "no dissector yet",
        "has no dissector",
        "have no dissector",
        "no dissector reads",
        "no dissector sends",
        "always not examined",
        "never examined",
        "nothing yet",
    ];

    pub(crate) fn summary() -> HealthSummary {
        let fixture = include_str!("../tests/fixtures/captures/wlroots-sway.json");
        health::interpret(&capture::parse(fixture, "fixture").unwrap())
    }

    /// The sentences of `text` that make one of [`CLAIMS`] and name a
    /// subject a mechanism reads, each with the subject it names.
    pub(crate) fn claims(text: &str) -> Vec<String> {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let beside = beside_an_unread_route(&summary());
        let mut found = Vec::new();
        for sentence in flat.split(". ").flat_map(|part| part.split('|')) {
            let lower = sentence.to_lowercase();
            if !CLAIMS.iter().any(|claim| lower.contains(claim)) {
                continue;
            }
            let names = |subject: &Subject| subject.terms.iter().any(|term| lower.contains(term));
            let about_an_unread_route = SUBJECTS
                .iter()
                .any(|subject| subject.mechanisms.is_empty() && names(subject));
            for subject in SUBJECTS.iter().filter(|subject| names(subject)) {
                let excused = about_an_unread_route && beside.contains(&subject.place);
                if !subject.mechanisms.is_empty() && !excused {
                    found.push(format!(
                        "`{}` is read by {}, and a text says otherwise: {}",
                        subject.place,
                        subject.mechanisms.join(", "),
                        sentence.trim()
                    ));
                }
            }
        }
        found
    }

    /// Every text of one command's help.
    pub(crate) fn text_of(doc: &super::CommandDoc) -> String {
        let mut text = format!(
            "{}. {}. {}. {}",
            doc.summary, doc.syntax, doc.needs, doc.notes
        );
        for (name, about) in doc.args {
            text.push_str(". ");
            text.push_str(name);
            text.push_str(": ");
            text.push_str(about);
        }
        text
    }

    /// The claims in the help of every command of one registry.
    pub(crate) fn in_help(commands: &[super::CommandDoc]) -> Vec<String> {
        commands
            .iter()
            .flat_map(|doc| {
                claims(&text_of(doc))
                    .into_iter()
                    .map(|claim| format!("help of `{}`: {claim}", doc.name))
            })
            .collect()
    }

    #[test]
    fn the_subjects_are_the_functions_and_routes_of_the_health_summary() {
        let summary = summary();
        let mut places: Vec<(&str, bool)> = Vec::new();
        for function in &summary.functions {
            places.push((function.name, true));
            places.extend(function.routes.iter().map(|r| (r.id, r.has_dissector)));
        }
        let listed: Vec<&str> = SUBJECTS.iter().map(|subject| subject.place).collect();
        for (place, has_dissector) in &places {
            let subject = SUBJECTS
                .iter()
                .find(|subject| subject.place == *place)
                .unwrap_or_else(|| {
                    panic!("`{place}` is in the health summary and not in SUBJECTS")
                });
            // What the summary says a dissector reads is what the list names
            // a mechanism for, and the other way around.
            assert_eq!(*has_dissector, !subject.mechanisms.is_empty(), "{place}");
            assert!(!subject.terms.is_empty(), "{place}");
        }
        for place in listed {
            assert!(
                places.iter().any(|(known, _)| *known == place),
                "`{place}` is in SUBJECTS and not in the health summary"
            );
        }
        // A mechanism named here is one this build has: The registry is
        // held to the same list by a test of its own.
        for mechanism in SUBJECTS.iter().flat_map(|subject| subject.mechanisms) {
            assert!(KNOWN_MECHANISMS.contains(mechanism), "{mechanism}");
        }
    }

    #[test]
    fn a_claim_is_found_where_a_dissector_reads_the_subject_and_nowhere_else() {
        // The three sentences the help of `dsitell health` and the README
        // went on saying.
        let stale = "Input has three: libei through the RemoteDesktop portal, the wlroots \
                     protocols, and kernel-level injection, which has no dissector and is \
                     listed as not examined. Clipboard, audio and outputs have no dissector \
                     yet and are always not examined. The virtual input protocols can be \
                     `present` and never `working`, because no dissector sends input through \
                     them yet. | Input | Kernel-level injection | Nothing yet: It is listed |";
        let found = claims(stale);
        for place in [
            "kernel_uinput",
            "Clipboard",
            "Audio",
            "Outputs",
            "wlr_virtual_input",
        ] {
            assert!(
                found
                    .iter()
                    .any(|claim| claim.starts_with(&format!("`{place}`"))),
                "{place}: {found:?}"
            );
        }

        // About one capture and about the format: Neither is a claim.
        for fine in [
            "not examined: no dissector looked, with the reason",
            "the capture lists no dissector for what the statement is about",
            "A time another client gave. No dissector writes it yet.",
            "Audio is read from the graph, and the clipboard through three routes.",
        ] {
            assert!(claims(fine).is_empty(), "{fine}: {:?}", claims(fine));
        }
        // KDE's output management was the one route with nothing behind it
        // until `dsido output set` got a driver for it. A text that still
        // says so is found like any other.
        assert_ne!(
            claims(
                "The outputs have one route that is listed and has no dissector yet, KDE's \
                 output management protocol."
            )
            .len(),
            0
        );
        assert_ne!(
            claims("The clipboard and KDE's output management have no dissector.").len(),
            0
        );
    }

    #[test]
    fn no_page_a_person_reads_says_a_dissector_is_missing_where_one_is_registered() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut pages = vec![root.join("README.md")];
        let mut reference: Vec<_> = std::fs::read_dir(root.join("docs/reference"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
            .collect();
        reference.sort();
        assert!(reference.len() >= 4, "{reference:?}");
        pages.extend(reference);
        let mut found = Vec::new();
        for page in pages {
            let text = std::fs::read_to_string(&page).unwrap();
            found.extend(
                claims(&text)
                    .into_iter()
                    .map(|claim| format!("{}: {claim}", page.display())),
            );
        }
        // The catalog is what `findings.md` is written from and what a
        // finding prints, so its texts are read here too.
        for kind in crate::lens::findings::CATALOG {
            let text = format!(
                "{}. {}. {}. {}",
                kind.title,
                kind.raised_when,
                kind.explanation,
                kind.action.unwrap_or_default()
            );
            found.extend(
                claims(&text)
                    .into_iter()
                    .map(|claim| format!("finding {}: {claim}", kind.id)),
            );
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
}
