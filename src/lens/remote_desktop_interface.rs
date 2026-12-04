//! What a capture shows of the draft remote desktop server interface,
//! `org.freedesktop.RemoteDesktop1`.
//!
//! The dissector records what a service exports from the service's own
//! introspection document. This lens reads those records and says three
//! things: Whether the interface is exported, what it exports, and where
//! that differs from the draft.
//!
//! The last of the three rests on a table, [`DRAFT`], which is the draft as
//! it was read on one day at one commit. The draft is not merged and its
//! implementations differ from it and from each other, so a difference from
//! the table is no fault of a service: It says which revision the service
//! follows. Every output of the comparison names the table's source and date.

use std::fmt::Write;

use serde::Serialize;

use crate::record::{Native, Record};

/// The dissector's mechanism identifier.
pub(crate) const MECHANISM: &str = "remote-desktop-interface";

/// The root interface. An object that exports it is a remote desktop
/// platform service in the draft's terms.
pub(crate) const ROOT_INTERFACE: &str = "org.freedesktop.RemoteDesktop1";

/// Where the table below was read, and when.
#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct DraftSource {
    pub url: &'static str,
    pub commit: &'static str,
    pub file: &'static str,
    pub read_on: &'static str,
    pub status: &'static str,
}

pub(crate) const DRAFT_SOURCE: DraftSource = DraftSource {
    url: "https://gitlab.freedesktop.org/xdg/xdg-specs/-/merge_requests/115",
    commit: "48b6522604c7b4f51e6c208bb671e6e8fff721e3",
    file: "remote-desktop/org.freedesktop.RemoteDesktop1.xml",
    read_on: "2026-11-27",
    status: "an open draft, not merged",
};

/// One interface as the draft defines it.
struct DraftInterface {
    name: &'static str,
    /// Name, the signature of what it takes, the signature of what it
    /// returns.
    methods: &'static [(&'static str, &'static str, &'static str)],
    /// Name, type, access.
    properties: &'static [(&'static str, &'static str, &'static str)],
    /// Name, the signature of its arguments.
    signals: &'static [(&'static str, &'static str)],
}

/// The four interfaces of the draft, member by member, as the file named in
/// [`DRAFT_SOURCE`] declares them at that commit.
const DRAFT: [DraftInterface; 4] = [
    DraftInterface {
        name: "org.freedesktop.RemoteDesktop1",
        methods: &[("CreateSession", "a{sv}a{sv}", "o")],
        properties: &[("Version", "u", "read"), ("Capabilities", "a{sv}", "read")],
        signals: &[],
    },
    DraftInterface {
        name: "org.freedesktop.RemoteDesktop1.Session",
        methods: &[
            ("Destroy", "a{sv}", ""),
            ("ConnectToEIS", "a{sv}", "h"),
            ("CreateVirtualMonitor", "a{sv}", "o"),
            ("EnableClipboard", "", "o"),
        ],
        properties: &[
            ("Options", "a{sv}", "readwrite"),
            ("Attributes", "a{sv}", "read"),
            ("Version", "u", "read"),
        ],
        signals: &[("Destroyed", "a{sv}")],
    },
    DraftInterface {
        name: "org.freedesktop.RemoteDesktop1.Monitor",
        methods: &[
            ("Remove", "", ""),
            ("OpenPipeWireStream", "a{sv}", "sa{sv}"),
            ("ClosePipeWireStream", "s", ""),
        ],
        properties: &[
            ("CursorModes", "au", "read"),
            ("Attributes", "a{sv}", "read"),
            ("Version", "u", "read"),
        ],
        signals: &[("Removed", "a{sv}")],
    },
    DraftInterface {
        name: "org.freedesktop.RemoteDesktop1.Clipboard",
        methods: &[
            ("Destroy", "", ""),
            ("SetSelection", "a{sv}", ""),
            ("SelectionWrite", "ua{sv}", "h"),
            ("SelectionWriteDone", "uba{sv}", ""),
            ("SelectionRead", "sa{sv}", "h"),
        ],
        properties: &[("SupportedTypes", "au", "read"), ("Version", "u", "read")],
        signals: &[
            ("SelectionOwnerChanged", "a{sv}"),
            ("SelectionTransfer", "sua{sv}"),
        ],
    },
];

/// A bus name that was looked up.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct NameSeen {
    /// The index of the record.
    pub record: usize,
    pub bus_name: String,
    /// Which source gives the name.
    pub named_by: Option<String>,
    pub has_owner: bool,
    /// Whether the bus could start a service for a name with no owner.
    /// Absent when the name has an owner, or when that was not read.
    pub activatable: Option<bool>,
}

/// One interface of one object, as a service exports it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Exported {
    pub record: usize,
    pub bus_name: String,
    pub path: String,
    pub interface: String,
    pub methods: Vec<String>,
    pub properties: Vec<String>,
    pub signals: Vec<String>,
}

/// One property of the root interface, as read.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct PropertySeen {
    pub name: String,
    pub value: String,
}

/// A session `.desktop` file, and the draft's key in it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct EntrySeen {
    pub record: usize,
    pub path: String,
    /// The key's value. Absent when the file has no such key or could not be
    /// read; `read` tells the two apart.
    pub value: Option<String>,
    pub read: bool,
}

/// Where what a service exports and the draft differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Difference {
    pub interface: String,
    pub what: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Summary {
    pub names: Vec<NameSeen>,
    /// Every interface under `org.freedesktop.RemoteDesktop1` that an object
    /// exports. The standard D-Bus interfaces are left out.
    pub exported: Vec<Exported>,
    /// Whether an object exports the root interface.
    pub root_interface_exported: bool,
    pub root_properties: Vec<PropertySeen>,
    /// Why the root interface's properties were not read, when they were
    /// not.
    pub root_properties_not_read: Option<String>,
    pub session_desktop: Option<String>,
    pub session_entries: Vec<EntrySeen>,
    /// Differences from the draft, for the interfaces that are exported.
    pub differs_from_draft: Vec<Difference>,
    /// Interfaces of the draft that no object here exports.
    pub draft_interfaces_not_seen: Vec<&'static str>,
    /// What `differs_from_draft` was compared against.
    pub draft: DraftSource,
}

fn of_member<'a>(
    records: &'a [Record],
    member: &'static str,
) -> impl Iterator<Item = (usize, &'a Record)> {
    records
        .iter()
        .enumerate()
        .filter(move |(_, r)| r.mechanism_id == MECHANISM && r.member == member)
}

fn text(record: &Record, key: &str) -> Option<String> {
    record
        .field(key)
        .and_then(Native::as_str)
        .map(str::to_owned)
}

fn flag(record: &Record, key: &str) -> Option<bool> {
    match record.field(key) {
        Some(Native::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// The types of a member's arguments in one direction, one after another.
/// An argument of a method that names no direction goes in, as D-Bus defines.
fn signature(member: &Native, direction: Option<&str>) -> String {
    member
        .get("args")
        .and_then(Native::as_list)
        .into_iter()
        .flatten()
        .filter(|arg| {
            let declared = arg.get("direction").and_then(Native::as_str);
            direction.is_none_or(|wanted| declared.unwrap_or("in") == wanted)
        })
        .filter_map(|arg| arg.get("type").and_then(Native::as_str))
        .collect()
}

fn members<'a>(record: &'a Record, key: &str) -> impl Iterator<Item = &'a Native> {
    record
        .field(key)
        .and_then(Native::as_list)
        .into_iter()
        .flatten()
}

fn name_of(member: &Native) -> &str {
    member
        .get("name")
        .and_then(Native::as_str)
        .unwrap_or_default()
}

/// A method as text: Its name, what it takes and what it returns.
fn method_text(member: &Native) -> String {
    format!(
        "{}({}) -> ({})",
        name_of(member),
        signature(member, Some("in")),
        signature(member, Some("out"))
    )
}

fn property_text(member: &Native) -> String {
    let said = |key: &str| member.get(key).and_then(Native::as_str).unwrap_or_default();
    format!("{} {} {}", name_of(member), said("type"), said("access"))
}

fn signal_text(member: &Native) -> String {
    format!("{}({})", name_of(member), signature(member, None))
}

fn exported_of((index, record): (usize, &Record)) -> Option<Exported> {
    let interface = text(record, "interface")?;
    interface.starts_with(ROOT_INTERFACE).then(|| Exported {
        record: index,
        bus_name: text(record, "bus_name").unwrap_or_default(),
        path: text(record, "path").unwrap_or_default(),
        interface,
        methods: members(record, "methods").map(method_text).collect(),
        properties: members(record, "properties").map(property_text).collect(),
        signals: members(record, "signals").map(signal_text).collect(),
    })
}

/// One kind of member, as the draft has it and as a service exports it, with
/// the differences between the two.
fn member_differences(
    interface: &str,
    kind: &str,
    drafted: &[String],
    exported: &[String],
    found: &mut Vec<Difference>,
) {
    let name =
        |text: &str| -> String { text.split(['(', ' ']).next().unwrap_or_default().to_owned() };
    for here in exported {
        match drafted.iter().find(|d| name(d) == name(here)) {
            Some(same) if same == here => {}
            Some(other) => found.push(Difference {
                interface: interface.to_owned(),
                what: format!("the {kind} is `{here}` here and `{other}` in the draft"),
            }),
            None => found.push(Difference {
                interface: interface.to_owned(),
                what: format!("the {kind} `{here}` is exported here and is not in the draft"),
            }),
        }
    }
    for there in drafted {
        if !exported.iter().any(|e| name(e) == name(there)) {
            found.push(Difference {
                interface: interface.to_owned(),
                what: format!("the {kind} `{there}` is in the draft and is not exported here"),
            });
        }
    }
}

fn differences(exported: &[Exported]) -> Vec<Difference> {
    let mut found = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for interface in exported {
        // The same interface on several objects is compared once.
        if seen.contains(&interface.interface.as_str()) {
            continue;
        }
        seen.push(&interface.interface);
        let Some(draft) = DRAFT.iter().find(|d| d.name == interface.interface) else {
            found.push(Difference {
                interface: interface.interface.clone(),
                what: "the interface is exported here and is not in the draft".to_owned(),
            });
            continue;
        };
        let methods: Vec<String> = draft
            .methods
            .iter()
            .map(|(name, takes, returns)| format!("{name}({takes}) -> ({returns})"))
            .collect();
        let properties: Vec<String> = draft
            .properties
            .iter()
            .map(|(name, kind, access)| format!("{name} {kind} {access}"))
            .collect();
        let signals: Vec<String> = draft
            .signals
            .iter()
            .map(|(name, arguments)| format!("{name}({arguments})"))
            .collect();
        let name = &interface.interface;
        member_differences(name, "method", &methods, &interface.methods, &mut found);
        member_differences(
            name,
            "property",
            &properties,
            &interface.properties,
            &mut found,
        );
        member_differences(name, "signal", &signals, &interface.signals, &mut found);
    }
    found
}

/// Summarize the dissector's records in a set of capture records.
pub(crate) fn summarize(records: &[Record]) -> Summary {
    let names = of_member(records, "bus_name")
        .map(|(index, r)| NameSeen {
            record: index,
            bus_name: text(r, "bus_name").unwrap_or_default(),
            named_by: text(r, "named_by"),
            has_owner: flag(r, "has_owner") == Some(true),
            activatable: flag(r, "activatable"),
        })
        .collect();
    let exported: Vec<Exported> = of_member(records, "interface")
        .filter_map(exported_of)
        .collect();
    let root_properties_record = of_member(records, "properties")
        .map(|(_, r)| r)
        .find(|r| text(r, "interface").as_deref() == Some(ROOT_INTERFACE));
    let root_properties = match root_properties_record.and_then(|r| r.field("properties")) {
        Some(read @ Native::Map(properties)) if read.why_not_read().is_none() => properties
            .iter()
            .map(|(name, value)| PropertySeen {
                name: name.clone(),
                value: value.to_text(),
            })
            .collect(),
        _ => Vec::new(),
    };
    Summary {
        names,
        root_interface_exported: exported.iter().any(|e| e.interface == ROOT_INTERFACE),
        root_properties,
        root_properties_not_read: root_properties_record
            .and_then(|r| r.field("properties"))
            .and_then(Native::why_not_read)
            .map(str::to_owned),
        session_desktop: of_member(records, "session_variable").find_map(|(_, r)| text(r, "value")),
        session_entries: of_member(records, "session_entry")
            .map(|(index, r)| EntrySeen {
                record: index,
                path: text(r, "path").unwrap_or_default(),
                value: text(r, "value"),
                read: r
                    .field("value")
                    .is_some_and(|value| value.why_not_read().is_none()),
            })
            .collect(),
        differs_from_draft: differences(&exported),
        draft_interfaces_not_seen: DRAFT
            .iter()
            .map(|d| d.name)
            .filter(|name| !exported.iter().any(|e| e.interface == *name))
            .collect(),
        exported,
        draft: DRAFT_SOURCE,
    }
}

/// What the records show of the interface's presence, for the health
/// summary: Whether the root interface is exported, with the records that
/// say so. Nothing comes back when the records hold no look at a bus name.
pub(crate) struct Presence {
    pub exported: bool,
    /// No name has an owner and the bus lists a service it could start for
    /// one of them: What that service would export was not read, so the
    /// interface is neither there nor shown to be missing.
    pub idle_service: bool,
    pub statement: String,
    pub records: Vec<usize>,
}

pub(crate) fn presence(records: &[Record]) -> Option<Presence> {
    let summary = summarize(records);
    if summary.names.is_empty() {
        return None;
    }
    let roots: Vec<&Exported> = summary
        .exported
        .iter()
        .filter(|e| e.interface == ROOT_INTERFACE)
        .collect();
    if let Some(root) = roots.first() {
        return Some(Presence {
            exported: true,
            idle_service: false,
            statement: format!(
                "`{}` exports {ROOT_INTERFACE} on {}",
                root.bus_name, root.path
            ),
            records: roots.iter().map(|e| e.record).collect(),
        });
    }
    let owned: Vec<&NameSeen> = summary.names.iter().filter(|n| n.has_owner).collect();
    let looked: Vec<String> = summary
        .names
        .iter()
        .map(|n| format!("`{}`", n.bus_name))
        .collect();
    let startable = owned.is_empty() && summary.names.iter().any(|n| n.activatable == Some(true));
    let statement = if owned.is_empty() {
        format!(
            "{} {} no owner on the session bus{}",
            looked.join(" and "),
            if looked.len() == 1 { "has" } else { "have" },
            if startable {
                ", and the bus lists a service it could start for one of them, which was not \
                 started, so what it would export was not read"
            } else {
                ""
            }
        )
    } else {
        format!(
            "`{}` has an owner on the session bus, and no object read from it exports \
             {ROOT_INTERFACE}",
            owned[0].bus_name
        )
    };
    Some(Presence {
        exported: false,
        idle_service: startable,
        statement,
        records: summary.names.iter().map(|n| n.record).collect(),
    })
}

/// Where what is exported differs from the draft, with the draft's source.
fn write_against_draft(out: &mut String, summary: &Summary) {
    if summary.exported.is_empty() {
        return;
    }
    let draft = &summary.draft;
    let _ = writeln!(
        out,
        "\nCompared with the draft as read on {} ({}, commit {}, {}): {} difference(s). The \
         draft is {}, so a difference says which revision a service follows and is no fault \
         of the service.",
        draft.read_on,
        draft.url,
        &draft.commit[..12],
        draft.file,
        summary.differs_from_draft.len(),
        draft.status
    );
    for difference in &summary.differs_from_draft {
        let _ = writeln!(out, "  {}: {}", difference.interface, difference.what);
    }
    if !summary.draft_interfaces_not_seen.is_empty() {
        let _ = writeln!(
            out,
            "Not seen on any object: {}. The draft puts these on objects that exist only \
             while a remote desktop service holds a session, so this says no such object \
             was there to read.",
            summary.draft_interfaces_not_seen.join(", ")
        );
    }
}

/// The summary as text for a person.
pub(crate) fn to_text(summary: &Summary) -> String {
    let mut out = String::new();
    out.push_str("Bus names looked up on the session bus:\n");
    for name in &summary.names {
        let state = match (name.has_owner, name.activatable) {
            (true, _) => "has an owner".to_owned(),
            (false, Some(true)) => "no owner; the bus could start a service for it".to_owned(),
            (false, Some(false)) => "no owner, and none the bus could start".to_owned(),
            (false, None) => "no owner".to_owned(),
        };
        let _ = writeln!(
            out,
            "  {:<34} {state}  (named by {})",
            name.bus_name,
            name.named_by.as_deref().unwrap_or("nothing recorded")
        );
    }
    if summary.names.is_empty() {
        out.push_str("  (none: the records hold no look at a bus name)\n");
    }

    if summary.root_interface_exported {
        let _ = writeln!(out, "\n{ROOT_INTERFACE} is exported.");
    } else {
        let _ = writeln!(
            out,
            "\n{ROOT_INTERFACE} is not exported by any object that was read."
        );
    }
    for interface in &summary.exported {
        let _ = writeln!(
            out,
            "\n  {} on {} of {}",
            interface.interface, interface.path, interface.bus_name
        );
        for (kind, list) in [
            ("method", &interface.methods),
            ("property", &interface.properties),
            ("signal", &interface.signals),
        ] {
            for member in list {
                let _ = writeln!(out, "    {kind:<9} {member}");
            }
        }
    }
    if !summary.root_properties.is_empty() {
        out.push_str("\nProperties of the root interface, as read:\n");
        for property in &summary.root_properties {
            let _ = writeln!(out, "  {} = {}", property.name, property.value);
        }
    }
    if let Some(reason) = &summary.root_properties_not_read {
        let _ = writeln!(
            out,
            "\nThe root interface's properties were not read: {reason}"
        );
    }

    let _ = writeln!(
        out,
        "\nSession files and the key the draft says a session that implements it sets \
         (XDG_SESSION_DESKTOP is {}):",
        summary.session_desktop.as_deref().unwrap_or("not set")
    );
    for entry in &summary.session_entries {
        let value = match (&entry.value, entry.read) {
            (Some(value), _) => format!("X-RemoteDesktop1-Supported={value}"),
            (None, true) => "the key is not there".to_owned(),
            (None, false) => "the file was not read".to_owned(),
        };
        let _ = writeln!(out, "  {}: {value}", entry.path);
    }
    if summary.session_entries.is_empty() {
        out.push_str("  (no session file was found)\n");
    }

    write_against_draft(&mut out, summary);
    out.push_str(
        "\nNo method of the interface was called. Whether a session can be created was not \
         examined.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture;

    const AS_DRAFTED: &str =
        include_str!("../../tests/fixtures/captures/remote-desktop-interface-as-drafted.json");
    const OTHER_REVISION: &str =
        include_str!("../../tests/fixtures/captures/remote-desktop-interface-other-revision.json");
    const ABSENT: &str =
        include_str!("../../tests/fixtures/captures/remote-desktop-interface-absent.json");

    fn records(text: &str) -> Vec<Record> {
        capture::parse(text, "fixture").unwrap().records
    }

    #[test]
    fn a_service_that_exports_what_the_draft_defines_differs_from_it_in_nothing() {
        let summary = summarize(&records(AS_DRAFTED));
        assert!(summary.root_interface_exported);
        assert_eq!(summary.differs_from_draft, []);
        let root = &summary.exported[0];
        assert_eq!(root.interface, ROOT_INTERFACE);
        assert_eq!(root.methods, ["CreateSession(a{sv}a{sv}) -> (o)"]);
        assert_eq!(
            root.properties,
            ["Version u read", "Capabilities a{sv} read"]
        );
        assert_eq!(
            summary
                .root_properties
                .iter()
                .map(|p| (p.name.as_str(), p.value.as_str()))
                .collect::<Vec<_>>(),
            [("Capabilities", "{persistence: true}"), ("Version", "1")]
        );
        // A session was there, so its objects' interfaces were read too, and
        // every interface of the draft was seen.
        assert_eq!(summary.draft_interfaces_not_seen, Vec::<&str>::new());
        assert_eq!(summary.session_desktop.as_deref(), Some("example"));
        let supported: Vec<&EntrySeen> = summary
            .session_entries
            .iter()
            .filter(|e| e.value.as_deref() == Some("true"))
            .collect();
        assert_eq!(supported.len(), 1);
        let text = to_text(&summary);
        assert!(text.contains("0 difference(s)"));
        assert!(text.contains("read on 2026-11-27"));
        assert!(text.contains("No method of the interface was called"));
    }

    #[test]
    fn a_service_of_another_revision_is_compared_member_by_member() {
        let summary = summarize(&records(OTHER_REVISION));
        assert!(summary.root_interface_exported);
        let said: Vec<&str> = summary
            .differs_from_draft
            .iter()
            .map(|d| d.what.as_str())
            .collect();
        assert!(
            said.contains(
                &"the property `AccessModes au read` is exported here and is not in the draft"
            ),
            "{said:?}"
        );
        assert!(
            said.contains(
                &"the property `Capabilities a{sv} read` is in the draft and is not exported here"
            ),
            "{said:?}"
        );
        // The method both have, with the same signature, is no difference.
        assert!(!said.iter().any(|what| what.contains("CreateSession")));
        // No session was there, so the three other interfaces were not seen,
        // which is said as that and not as a difference.
        assert_eq!(summary.draft_interfaces_not_seen.len(), 3);
        assert!(to_text(&summary).contains("no such object was there to read"));
    }

    #[test]
    fn a_member_with_another_signature_and_an_interface_the_draft_lacks_are_said() {
        let mut records = records(OTHER_REVISION);
        let root = records
            .iter_mut()
            .find(|r| {
                r.member == "interface" && text(r, "interface").as_deref() == Some(ROOT_INTERFACE)
            })
            .unwrap();
        let mut extra = root.clone();
        let Native::Map(fields) = &mut root.payload else {
            panic!("the interface's payload is a map");
        };
        // CreateSession with one argument fewer.
        let methods = fields.iter_mut().find(|(key, _)| key == "methods").unwrap();
        let Native::List(methods) = &mut methods.1 else {
            panic!("methods is a list");
        };
        let Native::Map(method) = &mut methods[0] else {
            panic!("a method is a map");
        };
        let Native::List(args) = &mut method[1].1 else {
            panic!("args is a list");
        };
        args.remove(1);

        let Native::Map(fields) = &mut extra.payload else {
            panic!("the interface's payload is a map");
        };
        fields
            .iter_mut()
            .find(|(key, _)| key == "interface")
            .unwrap()
            .1 = Native::Str("org.freedesktop.RemoteDesktop1.KeymapControl".to_owned());
        records.push(extra);

        let said: Vec<Difference> = summarize(&records).differs_from_draft;
        assert!(said.iter().any(|d| d.what
            == "the method is `CreateSession(a{sv}) -> (o)` here and `CreateSession(a{sv}a{sv}) -> \
                (o)` in the draft"));
        assert!(said.iter().any(|d| d.interface.ends_with("KeymapControl")
            && d.what == "the interface is exported here and is not in the draft"));
    }

    #[test]
    fn presence_is_read_from_the_records_and_from_nothing_else() {
        let present = presence(&records(AS_DRAFTED)).unwrap();
        assert!(present.exported);
        assert!(
            present
                .statement
                .contains("exports org.freedesktop.RemoteDesktop1 on")
        );
        assert_ne!(present.records.len(), 0);

        let absent = presence(&records(ABSENT)).unwrap();
        assert!(!absent.exported);
        assert!(
            absent
                .statement
                .contains("have no owner on the session bus")
        );
        assert_eq!(absent.records.len(), 2);

        // Records of other dissectors hold no look at the interface.
        let other = records(include_str!("../../tests/fixtures/captures/gnome.json"));
        assert!(presence(&other).is_none());
    }

    #[test]
    fn a_name_that_is_owned_and_exports_no_such_interface_is_not_called_present() {
        let mut records = records(OTHER_REVISION);
        records.retain(|r| r.member != "interface" && r.member != "properties");
        let seen = presence(&records).unwrap();
        assert!(!seen.exported);
        assert!(seen.statement.contains("has an owner"));
        assert!(seen.statement.contains("no object read from it exports"));
    }

    #[test]
    fn the_draft_table_names_each_member_once_and_says_where_it_was_read() {
        for interface in &DRAFT {
            assert!(interface.name.starts_with(ROOT_INTERFACE));
            let mut names: Vec<&str> = interface
                .methods
                .iter()
                .map(|m| m.0)
                .chain(interface.properties.iter().map(|p| p.0))
                .chain(interface.signals.iter().map(|s| s.0))
                .collect();
            let count = names.len();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), count, "{}", interface.name);
            // Every interface of the draft says which minor version it is.
            assert!(interface.properties.contains(&("Version", "u", "read")));
        }
        assert_eq!(DRAFT_SOURCE.commit.len(), 40);
        assert!(
            DRAFT_SOURCE
                .url
                .starts_with("https://gitlab.freedesktop.org/")
        );
    }
}
