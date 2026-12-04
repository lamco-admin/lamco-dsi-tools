# Display configuration interfaces: Where each was read

`dsido output set` changes an output through one of three interfaces, and no two desktops share one. This
page says, for the two that are not in a published protocol crate, what definition the code was written
to, where it was fetched from and when, and how the running desktop is held against it. Nothing about
either interface was written from memory.

The third, `wlr-output-management-unstable-v1` of wlroots compositors, comes from the `wayland-protocols-wlr`
crate and is not described here.

## Mutter: `org.gnome.Mutter.DisplayConfig`

| | |
|---|---|
| Project | mutter, of GNOME |
| File | `data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml` |
| Fetched from | <https://gitlab.gnome.org/GNOME/mutter/-/raw/55982815dc228fe3a885b5cecc8b3a27bea82b79/data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml> |
| Commit | `55982815dc228fe3a885b5cecc8b3a27bea82b79` of the branch `main`, committed 2026-11-12: The last commit to change the file on the day it was fetched |
| Fetched on | 2026-11-28 |
| SHA-256 of what was served | `e70bc311d0d845be4348a282a9d3b0cddbacfb0a026731cde18c363e23a1311d` |
| License of the project | `COPYING` at the same commit is the GNU General Public License, version 2. The file itself carries no license header |
| Also read | The same file at the tags `48.7` and `51.0`, the two GNOME releases this was written against |

The file is not kept in this repository and no code is generated from it. What was taken from it is a
description of an interface: The bus name, the object path, two method signatures, three numbers and the
names of the properties below. They are in `src/dissect/output/mutter_monitors_config.rs`, each with this
source beside it.

What the driver uses, as the file declares it:

| Member | Declared as |
|---|---|
| `GetCurrentState` | No argument in. Out: `serial` `u`, `monitors` `a((ssss)a(siiddada{sv})a{sv})`, `logical_monitors` `a(iiduba(ssss)a{sv})`, `properties` `a{sv}` |
| `ApplyMonitorsConfig` | In: `serial` `u`, `method` `u`, `logical_monitors` `a(iiduba(ssa{sv}))`, `properties` `a{sv}`. No value out |
| The methods of `ApplyMonitorsConfig` | 0 `verify`, 1 `temporary`, 2 `persistent` |
| `MonitorsChanged` | A signal with no argument, "emitted every time the screen configuration changes" |
| `ApplyMonitorsConfigAllowed` | A property, `b`, read only: "Whether calling the ApplyMonitorsConfig method is allowed" |

The two method signatures are the same in the file at `48.7`, at `51.0` and at the commit above. What
differs between those versions is elsewhere in the file (the backlight interfaces, the color modes and the
RGB range of a monitor), and none of it is in a value the driver reads by place.

A monitor of the answer is `((connector, vendor, product, serial), modes, properties)`, a mode
`(id, width, height, refresh rate, preferred scale, supported scales, properties)` with `is-current` and
`is-preferred` among its properties, and a logical monitor `(x, y, scale, transform, primary, monitors,
properties)`. A logical monitor of a configuration is `(x, y, scale, transform, primary, monitors)`, each
of its monitors `(connector, mode id, properties)`.

Three properties are written back, each only where the file allows it:

- `layout-mode`, of the configuration: "may only be set when changing the layout mode is supported", so it
  is sent, with the value that was read, only when the state's `supports-changing-layout-mode` is true.
- `underscanning`, of a monitor: "may only be set when underscanning is supported", so it is sent only for a
  monitor whose properties hold `is-underscanning`, with that value.
- `color-mode`, of a monitor, which the file says defaults to `default` when it is left out: It is sent
  with the value that was read, for a monitor that has one, so that a restore does not reset it.

One property is not written, and the driver refuses in its place: `monitors-for-lease`, the list of
monitors offered for lease, which "must not be listed in" the logical monitors. A session in which a
monitor has `is-for-lease` true is not changed, since a configuration that leaves the list out would
withdraw the lease.

### How the running service is held against it

A description that was read once says what the interface was on that day. So before the driver sends
anything it reads the description the running service gives of itself, through
`org.freedesktop.DBus.Introspectable`, takes from it the types of the values `GetCurrentState` answers
with and of the arguments `ApplyMonitorsConfig` takes, and compares them with the two signatures above.
The comparison is the capture's `interface_described` record, which holds both sides. Where they are not
the same, or a method is not declared, nothing is applied, the command ends as refused, and `dsitell
health` raises `OUT-008`. Where the answer of `GetCurrentState` then carries values this build does not
read at the places above, nothing is applied either: An answer of another shape is not guessed at.

The signal is not required. A service that does not declare `MonitorsChanged` can still be changed and
read again, and the capture then holds no `monitors_changed` record.

### Shapes the tests are held to

`GetCurrentState` was called by `dsisee output observe` on GNOME Shell 48.7 and on GNOME 51 on 2026-11-27,
and the two answers have one signature,
`(ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv})`. The test in the driver's file that reads a
state is written in the shape of those answers: One monitor on a connector, twenty-four modes there of
which the tests keep two, each mode's supported scales as single-precision numbers sent as doubles
(`1.5094339847564697` among them, which is why a scale that is asked for stands for the supported one
within 0.02 of it), `color-mode` and `is-for-lease` among the monitor's properties, one logical monitor,
and `layout-mode` 1 with `supports-changing-layout-mode` true. `ApplyMonitorsConfig` was called by `dsido
output set` on GNOME Shell 48.7, where a change of scale was applied, restored, and restored after an
interrupt; the README's table of runs holds it. It has not been called on GNOME 51 by this code.

## KWin: `kde_output_management_v2`

The definition is kept in this repository, unchanged, as `protocols/kde-output-management-v2.xml`, and
`protocols/README.md` has its address, commit, date, checksum and license (MIT-CMU). It is the file of
plasma-wayland-protocols at the tag `v1.23.0`, the same commit as the device definition beside it, and
describes version 22.

What the driver uses of it: `kde_output_management_v2.create_configuration`, and of
`kde_output_configuration_v2` the requests `mode`, `scale`, `transform`, `position`, `apply` and `destroy`
and the events `applied`, `failed` and, from version 12, `failure_reason`. All of the requests are in
version 1. The global is bound at the version the compositor advertises and never above 22: KWin 6.5.6
advertises 16 and KWin 6.8.2 advertises 22, as the captures of 2026-11-27 show.

The protocol has no request that tests a configuration, and the driver says so in every `action` record.
Its own description calls it "a desktop environment implementation detail" and goes on: "Regular clients
must not use this protocol. Backward incompatible changes may be added without bumping the major version
of the extension." A compositor that advertises a later version than 22 is therefore bound at 22,
where what is sent means what this file says it means.

No request of this protocol has been sent to a compositor by this code.
