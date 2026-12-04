# The draft remote desktop server interface

`org.freedesktop.RemoteDesktop1` is a proposed common D-Bus interface between a desktop and a remote desktop
server: The desktop (the draft calls it the platform service, or the host) exports it, and a remote desktop
service uses it to create a session, virtual monitors, a libei connection and clipboard integration. It was
proposed in June 2026. It is a draft and is not merged.

This page says what `dsisee session remote-desktop` and the `remote-desktop-interface` dissector are
grounded in, what they read, and what they do not.

## Sources, and when they were read

Everything here was read on **2026-11-27**.

| Source | Address | Revision read |
|---|---|---|
| The draft specification | <https://gitlab.freedesktop.org/xdg/xdg-specs/-/merge_requests/115> ("Draft: Add remote desktop platform API", opened 2026-06-12, last updated 2026-11-21, open) | Commit `48b6522604c7b4f51e6c208bb671e6e8fff721e3`: `remote-desktop/org.freedesktop.RemoteDesktop1.xml` and `remote-desktop/index.rst` |
| An implementation in Mutter | <https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/5029> (a merge request, not merged) | Commit `b46d3b382c5d1072ed654dbf2d9201c1e274771b`, 2026-11-13: `data/dbus-interfaces/org.freedesktop.RemoteDesktop1.xml` and the files that own the name |
| A prototype for KDE | <https://invent.kde.org/davidre/xdg-remote-desktop-kde> (a repository of its own, not part of KWin) | The default branch as of 2026-11-10 |
| A prototype for wlroots | <https://gitlab.freedesktop.org/wlroots/wlroots/-/merge_requests/5518> ("Draft: RemoteDesktop1 prototype (for discussion)", opened 2026-11-16) | Read for where it owns the name only |

The discussion on the specification's merge request was not read: Its notes need a login. So what the
authors intend where the draft and the implementations disagree is not known here.

## What the sources say

**Where the interface is.** The draft's text puts the interface `org.freedesktop.RemoteDesktop1` on the
object `/org/freedesktop/RemoteDesktop1` of the peer named `org.freedesktop.RemoteDesktop`, without a `1`,
and does not say which bus. Mutter's merge request and the KDE prototype own the name
`org.freedesktop.RemoteDesktop1`, with the `1`, on the session bus, and export the object at the same
path. Mutter puts session objects under `/org/freedesktop/RemoteDesktop1/Session/`.

**How a desktop says it implements it.** The draft says a desktop environment that implements the interface
sets `X-RemoteDesktop1-Supported=true` under `[Desktop Entry]` in the `.desktop` file that describes the
session.

**The interfaces of the draft**, at the commit above. `a{sv}` is a dictionary of options.

| Interface | Methods | Properties | Signals |
|---|---|---|---|
| `org.freedesktop.RemoteDesktop1` | `CreateSession(a{sv} options, a{sv} session_options) -> (o path)` | `Version` (`u`, read), `Capabilities` (`a{sv}`, read) | |
| `org.freedesktop.RemoteDesktop1.Session` | `Destroy(a{sv})`, `ConnectToEIS(a{sv}) -> (h fd)`, `CreateVirtualMonitor(a{sv}) -> (o path)`, `EnableClipboard() -> (o path)` | `Options` (`a{sv}`, readwrite), `Attributes` (`a{sv}`, read), `Version` (`u`, read) | `Destroyed(a{sv})` |
| `org.freedesktop.RemoteDesktop1.Monitor` | `Remove()`, `OpenPipeWireStream(a{sv}) -> (s id, a{sv} info)`, `ClosePipeWireStream(s id)` | `CursorModes` (`au`, read), `Attributes` (`a{sv}`, read), `Version` (`u`, read) | `Removed(a{sv})` |
| `org.freedesktop.RemoteDesktop1.Clipboard` | `Destroy()`, `SetSelection(a{sv})`, `SelectionWrite(u serial, a{sv}) -> (h fd)`, `SelectionWriteDone(u serial, b success, a{sv})`, `SelectionRead(s mime_type, a{sv}) -> (h fd)` | `SupportedTypes` (`au`, read), `Version` (`u`, read) | `SelectionOwnerChanged(a{sv})`, `SelectionTransfer(s mime_type, u serial, a{sv})` |

The `Session`, `Monitor` and `Clipboard` interfaces are on objects that exist only while a remote desktop
service holds a session. Monitors are listed through `org.freedesktop.DBus.ObjectManager` on the session's
path. The draft says the methods of a session are callable only by the peer that created it.

**The implementations differ from the draft.** Mutter's copy of the interface, at the commit above, has on
the root interface a property `AccessModes` (`au`) and no `Capabilities`; on `Session` the properties
`Properties` and `SessionState` and no `Attributes`, and a method `EnableKeymapControl`; and a further
interface, `org.freedesktop.RemoteDesktop1.KeymapControl`, that the draft does not have. Which of the two is
the later design was not established.

## What the dissector does with this

Because the draft and its implementations disagree on the bus name and on members, nothing is taken from a
table when a capture is taken:

- Both names are looked up on the session bus, and every owned name that starts with
  `org.freedesktop.RemoteDesktop1`. Each is recorded with whether it has an owner and, when it has none,
  whether the bus lists a service it could start.
- For a name with an owner, the object `/org/freedesktop/RemoteDesktop1` and the objects below it (three
  levels and 32 objects at most) are introspected, and each interface is recorded with every method,
  property and signal as the object's own introspection document declares them.
- The properties of each interface that has any are read with `GetAll` and recorded as returned, or as not
  read with the reason.
- `XDG_SESSION_DESKTOP` is recorded, and the key `X-RemoteDesktop1-Supported` from each `.desktop` file
  under `wayland-sessions` and `xsessions` in the data directories.

`docs/reference/capture-format.md` lists the records.

The table above is used in one place, by the lens behind the command's summary: What a service exports is
compared with the draft, member by member, and every difference is listed with the draft's address, commit
and date. A difference says which revision a service follows. It is not a fault of the service, and it
raises no finding.

`dsitell health` has one line for the interface, under "Also looked for": Present when an object exports
`org.freedesktop.RemoteDesktop1`, absent when it was looked for and none does, not examined otherwise. The
line decides no function's state, enters no overall state and raises no finding.

## What is not done

- **No method of the interface is called.** `CreateSession` creates a remote desktop session, and a session
  that takes control ends another one, so the instrument goes nowhere near it. Whether a session can be
  created, whether `ConnectToEIS` hands out a working libei socket, and whether a virtual monitor's PipeWire
  stream delivers buffers are not examined.
- **A name with no owner is not called.** The call would have the bus start a service.
- **The system bus is not searched.** The draft does not name a bus, and every implementation read uses the
  session bus.
- **The session file of the running session is not singled out.** Nothing read says for certain which
  `.desktop` file a session was started from, so every session file found is recorded with the key, beside
  `XDG_SESSION_DESKTOP`.

## What exercising it would need

A driver for this interface belongs in `dsido`, since `CreateSession` changes the machine. It would need:

1. A desktop that exports the interface. On 2026-11-27 that is a build of Mutter from merge request 5029, or
   one of the two prototypes; no capture of any of them has been taken with this toolkit.
2. The draft to settle, or a decision to follow one revision: The option keys of `CreateSession` differ
   between the draft (`persistent`, `takes-control`) and Mutter's copy (`persistent`,
   `persistence-token`, `allow-take-over-physical`).
3. The discussion on the merge request, to learn which of the diverging members are intended.
4. A machine nobody is using, since a controlling session ends another one.

The libei connection and the PipeWire stream such a session hands out are the same mechanisms the portal
routes use, so the existing libei and PipeWire stream code would read them.
