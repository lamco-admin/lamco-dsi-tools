//! The draft common interface for remote desktop servers,
//! `org.freedesktop.RemoteDesktop1`, as the session bus shows it.
//!
//! # What this is grounded in
//!
//! The interface is a draft and is not merged. Its definition was read on
//! 2026-11-27 from:
//!
//! - <https://gitlab.freedesktop.org/xdg/xdg-specs/-/merge_requests/115>,
//!   "Draft: Add remote desktop platform API", opened 2026-06-12, at commit
//!   `48b6522604c7b4f51e6c208bb671e6e8fff721e3`: The files
//!   `remote-desktop/org.freedesktop.RemoteDesktop1.xml` and
//!   `remote-desktop/index.rst`.
//! - <https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5029> at commit
//!   `b46d3b382c5d1072ed654dbf2d9201c1e274771b` (2026-11-13), and
//!   <https://invent.kde.org/davidre/xdg-remote-desktop-kde> (last change
//!   2026-11-10), for where implementations put it.
//!
//! Three things from those sources decide what is read here, and each is
//! recorded as read and never assumed:
//!
//! - The draft's text puts the interface on the object
//!   `/org/freedesktop/RemoteDesktop1` of the peer named
//!   `org.freedesktop.RemoteDesktop`, and does not say which bus. The two
//!   implementations own `org.freedesktop.RemoteDesktop1` on the session bus.
//!   Both names are looked up, on the session bus, and so is every owned
//!   name that starts with `org.freedesktop.RemoteDesktop1`.
//! - The draft and Mutter's copy of the interface differ (`Capabilities` in
//!   one, `AccessModes` in the other, and more), so no member is taken from a
//!   table. What a service exports is read from its own introspection
//!   document, and its properties with `GetAll`.
//! - The draft says a desktop that implements it sets
//!   `X-RemoteDesktop1-Supported=true` in the `.desktop` file that describes
//!   the session. The key is read from each session file found.
//!
//! # What is and is not done
//!
//! The dissector reads: Name ownership, introspection documents and
//! properties. It calls no method of the interface. `CreateSession` would
//! create a remote desktop session, which may end another one, so nothing
//! here goes near it. A name with no owner is never called, since the call
//! would have the bus start a service. The `Session`, `Monitor` and
//! `Clipboard` interfaces live on objects that exist only while a remote
//! desktop service holds a session; they are recorded when such objects are
//! there to introspect, and their absence says only that no session was.
//!
//! D-Bus carries no timestamp, so every record's only time is when the
//! instrument read it.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::capture::{CaptureSink, Gates};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::remote_desktop_interface as summary;
use crate::record::{Kind, Native, Record};
use crate::timing;
use crate::transport::dbus::{self, Bus, Interface};
use crate::transport::{Fault, host};

const MECHANISM: (&str, &str) = (
    "remote-desktop-interface",
    "session.remote_desktop_interface",
);

/// The name the implementations read on 2026-11-27 own.
const NAME_OF_IMPLEMENTATIONS: &str = "org.freedesktop.RemoteDesktop1";
/// The name the draft's text gives the peer.
const NAME_IN_DRAFT_TEXT: &str = "org.freedesktop.RemoteDesktop";
/// The object the draft's text and the implementations put the interface on.
const ROOT_PATH: &str = "/org/freedesktop/RemoteDesktop1";

/// The key the draft says a session's `.desktop` file carries.
const SESSION_KEY: &str = "X-RemoteDesktop1-Supported";
/// Where session `.desktop` files are, under each data directory.
const SESSION_DIRECTORIES: [&str; 2] = ["wayland-sessions", "xsessions"];

/// The standard interfaces every object has. Their shape is recorded like any
/// other, and their properties are not asked for: They have none.
const STANDARD_PREFIX: &str = "org.freedesktop.DBus.";

/// How far below the root object the walk goes. A session's objects are at
/// most three levels down in the implementations read (`Session/<id>`, then a
/// monitor or the clipboard).
const WALK_DEPTH: usize = 3;
/// How many objects the walk reads at most.
const WALK_OBJECTS: usize = 32;

// ── The introspection document ──────────────────────────────────────────────

/// One argument of a method or a signal, as the document declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Argument {
    pub name: Option<String>,
    pub signature: String,
    /// `in` or `out`, when the document says. A signal's arguments often
    /// carry none.
    pub direction: Option<String>,
}

/// A method or a signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Member {
    pub name: String,
    pub arguments: Vec<Argument>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Property {
    pub name: String,
    pub signature: String,
    pub access: String,
}

/// One interface of an object, as its introspection document declares it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct InterfaceShape {
    pub name: String,
    pub methods: Vec<Member>,
    pub properties: Vec<Property>,
    pub signals: Vec<Member>,
}

/// What an object's introspection document holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Introspected {
    pub interfaces: Vec<InterfaceShape>,
    /// The names of the object's child nodes.
    pub children: Vec<String>,
}

/// One tag of an XML document.
struct Tag<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, String)>,
    closing: bool,
    self_closing: bool,
}

impl Tag<'_> {
    fn attribute(&self, name: &str) -> Option<String> {
        self.attributes
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
    }
}

fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The name and the attributes of a tag, from the text between its angle
/// brackets.
fn tag_of(inside: &str) -> Option<Tag<'_>> {
    let closing = inside.starts_with('/');
    let inside = inside.trim_start_matches('/');
    let self_closing = inside.trim_end().ends_with('/');
    let inside = inside.trim_end().trim_end_matches('/');
    let name_end = inside
        .find(|c: char| c.is_whitespace())
        .unwrap_or(inside.len());
    let (name, mut rest) = inside.split_at(name_end);
    if name.is_empty() {
        return None;
    }
    let mut attributes = Vec::new();
    while let Some(equals) = rest.find('=') {
        let key = rest[..equals].trim();
        let value = rest[equals + 1..].trim_start();
        let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let Some(end) = value[1..].find(quote) else {
            break;
        };
        attributes.push((key, unescaped(&value[1..=end])));
        rest = &value[end + 2..];
    }
    Some(Tag {
        name,
        attributes,
        closing,
        self_closing,
    })
}

/// The tags of a document, in order. Comments, processing instructions and
/// the document type are passed over.
///
/// An introspection document is machine-written XML of one small vocabulary,
/// so its tags are scanned for here and no XML parser is brought in for it.
fn tags(xml: &str) -> Vec<Tag<'_>> {
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        let skip_to = |text: &str, end: &str| text.find(end).map(|at| at + end.len());
        let next = if rest.starts_with("<!--") {
            skip_to(rest, "-->")
        } else if rest.starts_with("<?") {
            skip_to(rest, "?>")
        } else if rest.starts_with("<!") {
            skip_to(rest, ">")
        } else {
            let end = rest.find('>');
            if let Some(tag) = end.and_then(|end| tag_of(&rest[1..end])) {
                found.push(tag);
            }
            end.map(|end| end + 1)
        };
        match next {
            Some(next) => rest = &rest[next..],
            None => break,
        }
    }
    found
}

fn argument_of(tag: &Tag<'_>) -> Argument {
    Argument {
        name: tag.attribute("name"),
        signature: tag.attribute("type").unwrap_or_default(),
        direction: tag.attribute("direction"),
    }
}

/// Which list of the interface being read an `arg` belongs to.
#[derive(Clone, Copy)]
enum Within {
    Method,
    Signal,
}

/// Read an object's introspection document: Its interfaces with their
/// members, and the names of its child nodes. What belongs to a child node
/// is the child's and is left to its own document.
pub(crate) fn parse_introspection(xml: &str) -> Introspected {
    let mut read = Introspected::default();
    let mut node_depth = 0_usize;
    let mut within: Option<Within> = None;
    for tag in tags(xml) {
        match (tag.name, tag.closing) {
            ("node", false) => {
                if node_depth == 1
                    && let Some(name) = tag.attribute("name")
                {
                    read.children.push(name);
                }
                if !tag.self_closing {
                    node_depth += 1;
                }
            }
            ("node", true) => node_depth = node_depth.saturating_sub(1),
            _ if node_depth != 1 => {}
            ("interface", false) => read.interfaces.push(InterfaceShape {
                name: tag.attribute("name").unwrap_or_default(),
                ..InterfaceShape::default()
            }),
            ("method" | "signal", true) => within = None,
            (kind @ ("method" | "signal"), false) => {
                let Some(interface) = read.interfaces.last_mut() else {
                    continue;
                };
                let member = Member {
                    name: tag.attribute("name").unwrap_or_default(),
                    arguments: Vec::new(),
                };
                let (list, inside) = if kind == "method" {
                    (&mut interface.methods, Within::Method)
                } else {
                    (&mut interface.signals, Within::Signal)
                };
                list.push(member);
                within = (!tag.self_closing).then_some(inside);
            }
            ("arg", false) => {
                let Some(interface) = read.interfaces.last_mut() else {
                    continue;
                };
                let member = match within {
                    Some(Within::Method) => interface.methods.last_mut(),
                    Some(Within::Signal) => interface.signals.last_mut(),
                    None => None,
                };
                if let Some(member) = member {
                    member.arguments.push(argument_of(&tag));
                }
            }
            ("property", false) => {
                if let Some(interface) = read.interfaces.last_mut() {
                    interface.properties.push(Property {
                        name: tag.attribute("name").unwrap_or_default(),
                        signature: tag.attribute("type").unwrap_or_default(),
                        access: tag.attribute("access").unwrap_or_default(),
                    });
                }
            }
            _ => {}
        }
    }
    read
}

// ── Records ─────────────────────────────────────────────────────────────────

fn snapshot(member: &str, fields: Vec<(String, Native)>, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        member,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

fn text(value: &str) -> Native {
    Native::Str(value.to_owned())
}

fn field(key: &str, value: Native) -> (String, Native) {
    (key.to_owned(), value)
}

/// One bus name that was looked up: Who names it, whether it has an owner,
/// and when it has none whether the bus could start a service for it.
fn bus_name_record(
    bus_name: &str,
    named_by: &str,
    owner: Option<&str>,
    activatable: Option<Result<bool, Fault>>,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![
        field("bus", text("session")),
        field("bus_name", text(bus_name)),
        field("named_by", text(named_by)),
        field("has_owner", Native::Bool(owner.is_some())),
        field("owner", owner.map_or(Native::Null, text)),
    ];
    if let Some(activatable) = activatable {
        fields.push(field(
            "activatable",
            match activatable {
                Ok(listed) => Native::Bool(listed),
                Err(fault) => Native::not_read(fault.to_string()),
            },
        ));
    }
    snapshot("bus_name", fields, arrival_ns)
}

/// One object of a service: The interfaces its introspection document lists
/// and its child nodes, or why the document could not be read.
fn object_record(
    bus_name: &str,
    path: &str,
    read: Result<&Introspected, &Fault>,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![field("bus_name", text(bus_name)), field("path", text(path))];
    match read {
        Ok(read) => {
            let names = |names: Vec<&str>| Native::List(names.into_iter().map(text).collect());
            fields.push(field(
                "interfaces",
                names(read.interfaces.iter().map(|i| i.name.as_str()).collect()),
            ));
            fields.push(field(
                "children",
                names(read.children.iter().map(String::as_str).collect()),
            ));
        }
        Err(fault) => fields.push(field("interfaces", Native::not_read(fault.to_string()))),
    }
    snapshot("object", fields, arrival_ns)
}

fn argument_native(argument: &Argument) -> Native {
    let mut fields = vec![field(
        "name",
        argument.name.as_deref().map_or(Native::Null, text),
    )];
    fields.push(field("type", text(&argument.signature)));
    if let Some(direction) = &argument.direction {
        fields.push(field("direction", text(direction)));
    }
    Native::Map(fields)
}

fn member_native(member: &Member) -> Native {
    Native::Map(vec![
        field("name", text(&member.name)),
        field(
            "args",
            Native::List(member.arguments.iter().map(argument_native).collect()),
        ),
    ])
}

/// One interface of one object, with every member as the object's own
/// introspection document declares it. Nothing here comes from a table.
fn interface_record(
    bus_name: &str,
    path: &str,
    interface: &InterfaceShape,
    arrival_ns: u64,
) -> Record {
    let properties = interface
        .properties
        .iter()
        .map(|property| {
            Native::Map(vec![
                field("name", text(&property.name)),
                field("type", text(&property.signature)),
                field("access", text(&property.access)),
            ])
        })
        .collect();
    snapshot(
        "interface",
        vec![
            field("bus_name", text(bus_name)),
            field("path", text(path)),
            field("interface", text(&interface.name)),
            field(
                "methods",
                Native::List(interface.methods.iter().map(member_native).collect()),
            ),
            field("properties", Native::List(properties)),
            field(
                "signals",
                Native::List(interface.signals.iter().map(member_native).collect()),
            ),
        ],
        arrival_ns,
    )
}

/// The properties of one interface of one object, as `GetAll` returned them,
/// or why they could not be read.
fn properties_record(
    bus_name: &str,
    path: &str,
    interface: &str,
    read: Result<Vec<(String, Native)>, Fault>,
    arrival_ns: u64,
) -> Record {
    snapshot(
        "properties",
        vec![
            field("bus_name", text(bus_name)),
            field("path", text(path)),
            field("interface", text(interface)),
            field(
                "properties",
                match read {
                    Ok(properties) => Native::Map(properties),
                    Err(fault) => Native::not_read(fault.to_string()),
                },
            ),
        ],
        arrival_ns,
    )
}

/// Objects below the root that were not read because the walk has a bound.
fn walk_bound_record(bus_name: &str, not_read: &[String], arrival_ns: u64) -> Record {
    snapshot(
        "objects_not_read",
        vec![
            field("bus_name", text(bus_name)),
            field(
                "paths",
                Native::List(not_read.iter().map(|path| text(path)).collect()),
            ),
            field(
                "reason",
                text(&format!(
                    "the walk reads at most {WALK_OBJECTS} objects, {WALK_DEPTH} levels below \
                     {ROOT_PATH}"
                )),
            ),
        ],
        arrival_ns,
    )
}

/// The value of a key in the `[Desktop Entry]` group of a `.desktop` file.
fn desktop_entry_value(contents: &str, key: &str) -> Option<String> {
    let mut in_group = false;
    for line in contents.lines().map(str::trim) {
        if line.starts_with('[') {
            in_group = line == "[Desktop Entry]";
            continue;
        }
        if !in_group || line.starts_with('#') {
            continue;
        }
        if let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim().to_owned());
        }
    }
    None
}

/// One session `.desktop` file, with the draft's key as the file has it: The
/// value, `null` when the key is not there, or not read with the reason.
fn session_entry_record(path: &Path, contents: Result<String, Fault>, arrival_ns: u64) -> Record {
    let value = match contents {
        Ok(contents) => {
            desktop_entry_value(&contents, SESSION_KEY).map_or(Native::Null, Native::Str)
        }
        Err(fault) => Native::not_read(fault.to_string()),
    };
    snapshot(
        "session_entry",
        vec![
            field("path", text(&path.display().to_string())),
            field("group", text("Desktop Entry")),
            field("key", text(SESSION_KEY)),
            field("value", value),
        ],
        arrival_ns,
    )
}

/// The session variable that names the session's `.desktop` file, as set.
fn session_variable_record(value: Option<String>, arrival_ns: u64) -> Record {
    snapshot(
        "session_variable",
        vec![
            field("name", text("XDG_SESSION_DESKTOP")),
            field(
                "value",
                value.map_or_else(|| Native::not_read("the variable is not set"), Native::Str),
            ),
            field("source", text("environment variable of this process")),
        ],
        arrival_ns,
    )
}

/// The directories session `.desktop` files are looked for in.
fn session_directories(data_dirs: Option<&str>) -> Vec<PathBuf> {
    let system = data_dirs
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or("/usr/local/share:/usr/share");
    let mut directories: Vec<PathBuf> = Vec::new();
    for base in system.split(':').filter(|dir| !dir.is_empty()) {
        for kind in SESSION_DIRECTORIES {
            let directory = Path::new(base).join(kind);
            if !directories.contains(&directory) {
                directories.push(directory);
            }
        }
    }
    directories
}

// ── Reading the bus ─────────────────────────────────────────────────────────

/// The path of a child node.
fn child_path(parent: &str, child: &str) -> String {
    if parent.ends_with('/') {
        format!("{parent}{child}")
    } else {
        format!("{parent}/{child}")
    }
}

/// Read the objects of one service, from the root down, within the bounds.
async fn object_records(conn: &zbus::Connection, bus_name: &str) -> Vec<Record> {
    let mut records = Vec::new();
    let mut to_read = vec![(ROOT_PATH.to_owned(), 0_usize)];
    let mut read_so_far = 0;
    let mut beyond_bounds: Vec<String> = Vec::new();
    while let Some((path, depth)) = to_read.pop() {
        if read_so_far == WALK_OBJECTS {
            beyond_bounds.push(path);
            continue;
        }
        read_so_far += 1;
        let document = dbus::introspection_xml(conn, bus_name, &path).await;
        let read = document.as_deref().map(parse_introspection);
        records.push(object_record(
            bus_name,
            &path,
            read.as_ref().map_err(|fault| *fault),
            timing::monotonic_now_ns(),
        ));
        let Ok(read) = read else { continue };
        for interface in &read.interfaces {
            records.push(interface_record(
                bus_name,
                &path,
                interface,
                timing::monotonic_now_ns(),
            ));
            if interface.name.starts_with(STANDARD_PREFIX) || interface.properties.is_empty() {
                continue;
            }
            let at = Interface {
                destination: bus_name,
                path: &path,
                name: &interface.name,
            };
            let properties = dbus::properties(conn, at).await;
            records.push(properties_record(
                bus_name,
                &path,
                &interface.name,
                properties,
                timing::monotonic_now_ns(),
            ));
        }
        for child in read.children.iter().rev() {
            let child = child_path(&path, child);
            if depth == WALK_DEPTH {
                beyond_bounds.push(child);
            } else {
                to_read.push((child, depth + 1));
            }
        }
    }
    if !beyond_bounds.is_empty() {
        records.push(walk_bound_record(
            bus_name,
            &beyond_bounds,
            timing::monotonic_now_ns(),
        ));
    }
    records
}

/// The names to look up: The two the sources give, then every owned name
/// under the implementations' name.
async fn names_to_look_up(conn: &zbus::Connection) -> Result<Vec<(String, &'static str)>, Fault> {
    let mut names = vec![
        (
            NAME_OF_IMPLEMENTATIONS.to_owned(),
            "the implementations read on 2026-11-27",
        ),
        (NAME_IN_DRAFT_TEXT.to_owned(), "the text of the draft"),
    ];
    for owned in dbus::owned_names(conn).await? {
        if owned.starts_with(NAME_OF_IMPLEMENTATIONS)
            && names.iter().all(|(name, _)| *name != owned)
        {
            names.push((owned, "an owned name under org.freedesktop.RemoteDesktop1"));
        }
    }
    Ok(names)
}

async fn observe_interface() -> Result<Vec<Record>, FellShort> {
    let conn = dbus::connect(Bus::Session).await?;
    let mut records = Vec::new();
    let names = match names_to_look_up(&conn).await {
        Ok(names) => names,
        Err(fault) => return Err(FellShort::after(records, fault)),
    };
    for (bus_name, named_by) in names {
        let owner = match dbus::name_owner(&conn, &bus_name).await {
            Ok(owner) => owner,
            Err(fault) => return Err(FellShort::after(records, fault)),
        };
        let activatable = match owner {
            Some(_) => None,
            None => Some(dbus::is_activatable(&conn, &bus_name).await),
        };
        records.push(bus_name_record(
            &bus_name,
            named_by,
            owner.as_deref(),
            activatable,
            timing::monotonic_now_ns(),
        ));
        // A name with no owner is not called: The call would have the bus
        // start a service, and this dissector starts nothing.
        if owner.is_some() {
            records.extend(object_records(&conn, &bus_name).await);
        }
    }

    records.push(session_variable_record(
        host::env_var("XDG_SESSION_DESKTOP"),
        timing::monotonic_now_ns(),
    ));
    for path in session_directories(host::env_var("XDG_DATA_DIRS").as_deref())
        .iter()
        .flat_map(|directory| host::files_named(directory, "", ".desktop"))
    {
        let contents = host::read_text(&path);
        records.push(session_entry_record(
            &path,
            contents,
            timing::monotonic_now_ns(),
        ));
    }
    Ok(records)
}

struct InterfaceDissector {
    descriptor: Descriptor,
}

#[async_trait::async_trait(?Send)]
impl Dissector for InterfaceDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        observe_interface().await
    }
}

/// The dissector. It reads names, introspection documents and properties, so
/// it shows no dialog, needs no privilege and changes nothing.
pub(crate) fn dissector() -> Box<dyn Dissector> {
    Box::new(InterfaceDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "session",
            transport: "dbus",
            observability: "polled",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
    })
}

/// `session remote-desktop`: Read the interface and say what was found.
pub(crate) async fn run(tool: &'static str, sink: &CaptureSink) -> Result<()> {
    if !sink.json {
        println!(
            "=== The draft remote desktop server interface (org.freedesktop.RemoteDesktop1) ==="
        );
        println!(
            "Read from the session bus: Name ownership, introspection and properties. No method \
             of the interface is called.\n"
        );
    }
    let capture = dissector::capture_from(tool, dissector().as_mut()).await?;
    let said = summary::summarize(&capture.records);
    if !sink.emit(&capture.with_summary(&said))? {
        print!("{}", summary::to_text(&said));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The root object as a service that exports the draft's interface
    /// answers `Introspect`, with a child node and a nested one.
    const ROOT: &str = include_str!("../../../tests/fixtures/remote-desktop/root-as-drafted.xml");
    /// A session object, with the draft's `Session` interface and the object
    /// manager.
    const SESSION: &str = include_str!("../../../tests/fixtures/remote-desktop/session.xml");

    #[test]
    fn an_introspection_document_gives_each_interface_with_its_members_as_declared() {
        let read = parse_introspection(ROOT);
        let names: Vec<&str> = read.interfaces.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "org.freedesktop.DBus.Properties",
                "org.freedesktop.DBus.Introspectable",
                "org.freedesktop.RemoteDesktop1"
            ]
        );
        let root = &read.interfaces[2];
        assert_eq!(root.methods.len(), 1);
        let create = &root.methods[0];
        assert_eq!(create.name, "CreateSession");
        assert_eq!(
            create
                .arguments
                .iter()
                .map(|a| (
                    a.name.as_deref(),
                    a.signature.as_str(),
                    a.direction.as_deref()
                ))
                .collect::<Vec<_>>(),
            [
                (Some("options"), "a{sv}", Some("in")),
                (Some("session_options"), "a{sv}", Some("in")),
                (Some("path"), "o", Some("out")),
            ]
        );
        assert_eq!(
            root.properties,
            [
                Property {
                    name: "Version".to_owned(),
                    signature: "u".to_owned(),
                    access: "read".to_owned()
                },
                Property {
                    name: "Capabilities".to_owned(),
                    signature: "a{sv}".to_owned(),
                    access: "read".to_owned()
                },
            ]
        );
        assert_eq!(root.signals.len(), 0);
        // The child node is named, and what is inside it is the child's.
        assert_eq!(read.children, ["Session"]);
    }

    #[test]
    fn signals_and_members_without_arguments_are_read_and_comments_are_passed_over() {
        let read = parse_introspection(SESSION);
        let session = read
            .interfaces
            .iter()
            .find(|i| i.name == "org.freedesktop.RemoteDesktop1.Session")
            .unwrap();
        assert_eq!(
            session
                .methods
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            [
                "Destroy",
                "ConnectToEIS",
                "CreateVirtualMonitor",
                "EnableClipboard"
            ]
        );
        assert_eq!(session.signals.len(), 1);
        assert_eq!(session.signals[0].name, "Destroyed");
        assert_eq!(session.signals[0].arguments[0].signature, "a{sv}");
        let options = session
            .properties
            .iter()
            .find(|p| p.name == "Options")
            .unwrap();
        assert_eq!(options.access, "readwrite");
        // A method the comment in the fixture names is not a member.
        assert!(!session.methods.iter().any(|m| m.name == "NotAMethod"));
        assert_eq!(read.children, ["m0", "clipboard"]);
    }

    #[test]
    fn a_document_that_is_not_one_reads_as_nothing_and_does_not_panic() {
        for text in [
            "",
            "<",
            "<node",
            "<node><interface",
            "not xml at all",
            "<a b=>",
        ] {
            let read = parse_introspection(text);
            assert!(read.interfaces.is_empty(), "{text}");
        }
        // Escaped characters in an attribute come back as the characters.
        let read = parse_introspection(
            "<node><interface name='x'><property name=\"a&amp;b\" type=\"s\" access=\"read\"/>\
             </interface></node>",
        );
        assert_eq!(read.interfaces[0].properties[0].name, "a&b");
    }

    #[test]
    fn a_name_with_no_owner_says_whether_the_bus_could_start_it_and_one_with_an_owner_does_not() {
        let absent = bus_name_record(
            NAME_OF_IMPLEMENTATIONS,
            "the implementations read on 2026-11-27",
            None,
            Some(Ok(false)),
            7,
        );
        assert_eq!(absent.member, "bus_name");
        assert!(matches!(
            absent.field("has_owner"),
            Some(Native::Bool(false))
        ));
        assert!(matches!(absent.field("owner"), Some(Native::Null)));
        assert!(matches!(
            absent.field("activatable"),
            Some(Native::Bool(false))
        ));

        let unread = bus_name_record(
            NAME_IN_DRAFT_TEXT,
            "the text of the draft",
            None,
            Some(Err(Fault::failed("the bus did not answer"))),
            8,
        );
        assert!(
            unread
                .field("activatable")
                .and_then(Native::why_not_read)
                .is_some()
        );

        let owned = bus_name_record(NAME_OF_IMPLEMENTATIONS, "x", Some(":1.44"), None, 9);
        assert!(matches!(owned.field("has_owner"), Some(Native::Bool(true))));
        assert!(owned.field("activatable").is_none());
    }

    #[test]
    fn an_object_and_its_interface_are_recorded_as_the_document_declares_them() {
        let read = parse_introspection(ROOT);
        let object = object_record(NAME_OF_IMPLEMENTATIONS, ROOT_PATH, Ok(&read), 1);
        assert_eq!(
            object
                .field("interfaces")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(3)
        );
        let interface =
            interface_record(NAME_OF_IMPLEMENTATIONS, ROOT_PATH, &read.interfaces[2], 2);
        let first_argument = interface
            .field("methods")
            .and_then(Native::as_list)
            .and_then(|methods| methods[0].get("args"))
            .and_then(Native::as_list)
            .map(|args| args[0].clone())
            .unwrap();
        assert_eq!(
            first_argument.get("type").and_then(Native::as_str),
            Some("a{sv}")
        );
        assert_eq!(
            first_argument.get("direction").and_then(Native::as_str),
            Some("in")
        );

        // An object that would not describe itself keeps the reason.
        let fault = Fault::refused("not for this caller");
        let closed = object_record(NAME_OF_IMPLEMENTATIONS, "/x", Err(&fault), 3);
        assert!(
            closed
                .field("interfaces")
                .and_then(Native::why_not_read)
                .unwrap()
                .contains("not for this caller")
        );
        assert!(closed.field("children").is_none());
    }

    #[test]
    fn properties_are_kept_as_read_and_a_refusal_is_kept_as_the_reason() {
        let read = properties_record(
            NAME_OF_IMPLEMENTATIONS,
            ROOT_PATH,
            "org.freedesktop.RemoteDesktop1",
            Ok(vec![("Version".to_owned(), Native::U32(1))]),
            4,
        );
        assert!(matches!(
            read.payload.at(&["properties", "Version"]),
            Some(Native::U32(1))
        ));
        let refused = properties_record(
            NAME_OF_IMPLEMENTATIONS,
            "/x",
            "org.freedesktop.RemoteDesktop1.Session",
            Err(Fault::refused("only the peer that created the session")),
            5,
        );
        assert!(
            refused
                .field("properties")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn the_session_key_is_read_from_the_desktop_entry_group_only() {
        let supported = "[Desktop Entry]\nName=Example\nX-RemoteDesktop1-Supported=true\n";
        assert_eq!(
            desktop_entry_value(supported, SESSION_KEY).as_deref(),
            Some("true")
        );
        let elsewhere = "[Desktop Entry]\nName=Example\n[Other]\nX-RemoteDesktop1-Supported=true\n";
        assert_eq!(desktop_entry_value(elsewhere, SESSION_KEY), None);
        let commented = "[Desktop Entry]\n# X-RemoteDesktop1-Supported=true\n";
        assert_eq!(desktop_entry_value(commented, SESSION_KEY), None);

        let entry = session_entry_record(
            Path::new("/usr/share/wayland-sessions/example.desktop"),
            Ok(supported.to_owned()),
            6,
        );
        assert_eq!(entry.field("value").and_then(Native::as_str), Some("true"));
        // A file without the key has the protocol's "no value", which is not
        // the same as a file that could not be read.
        let without = session_entry_record(Path::new("/x.desktop"), Ok(elsewhere.to_owned()), 7);
        assert!(matches!(without.field("value"), Some(Native::Null)));
        let unreadable = session_entry_record(
            Path::new("/y.desktop"),
            Err(Fault::failed("permission denied")),
            8,
        );
        assert!(
            unreadable
                .field("value")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn session_files_are_looked_for_under_each_data_directory_once() {
        assert_eq!(
            session_directories(Some("/a:/b:/a")),
            [
                PathBuf::from("/a/wayland-sessions"),
                PathBuf::from("/a/xsessions"),
                PathBuf::from("/b/wayland-sessions"),
                PathBuf::from("/b/xsessions"),
            ]
        );
        assert_eq!(session_directories(None).len(), 4);
    }

    #[test]
    fn the_dissector_reads_and_is_gated_by_nothing() {
        let dissector = dissector();
        assert_eq!(dissector.descriptor().gates, Gates::NONE);
        assert_eq!(dissector.descriptor().mechanism_id, summary::MECHANISM);
        assert_eq!(child_path("/a", "b"), "/a/b");
        assert_eq!(child_path("/", "b"), "/b");
    }
}
