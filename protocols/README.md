# Protocol definitions kept in this repository

A Wayland protocol is defined by an XML file, and a client's types are generated from it. Where a published
crate holds the definition a dissector needs, the crate is used. This directory holds the definitions no
crate in the dependency tree has at the version needed, each unchanged from its source, with where it came
from.

## `kde-output-device-v2.xml`

The definition of `kde_output_device_registry_v2`, `kde_output_device_v2` and `kde_output_device_mode_v2`,
each at version 26. KWin describes each output through them. The `kde-output-device` dissector's types are
generated from this file by `wayland-scanner` (`src/dissect/output/kde_output_device_protocol.rs`).

| | |
|---|---|
| Project | plasma-wayland-protocols, of KDE |
| File | `src/protocols/kde-output-device-v2.xml` |
| Fetched from | <https://invent.kde.org/libraries/plasma-wayland-protocols/-/raw/c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e/src/protocols/kde-output-device-v2.xml> |
| Commit | `c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e`, the tag `v1.23.0`, committed 2026-09-24 |
| Fetched on | 2026-11-27 |
| SHA-256 | `710d2474e846dfcb20dfa8b84ddcac28be24386d2c8910c5c462a88aa2807c06` |
| License | MIT-CMU, by the `SPDX-License-Identifier` in the file's own header |

The file is byte for byte what that address served. Its header, which names the copyright holders and the
license, is intact. The branch `master` held the same file on the day it was fetched (commit
`cd65734cccdf2c60b2e446b0e6416400e697755d`).

Why it is here and not taken from a crate: `wayland-protocols-plasma` 0.3.12 holds version 11 of this file,
which has no `kde_output_device_registry_v2`. KWin 6.8.2 advertises that interface at version 26 and no
`kde_output_device_v2` global, so its outputs cannot be read from the crate's copy.

The file holds no interface that changes an output. Those are in another file of the same project,
`kde-output-management-v2.xml`, which is kept here beside it and described below. The two stay two files,
as they are upstream: The dissector that only reads generates its types from this one alone, and a test in
`src/dissect/output/kde_output_device.rs` fails if this file ever holds a management interface or that
dissector names one.

To update it, fetch the file again at a tag, replace it whole, and change this table, the doc comment of
`src/dissect/output/kde_output_device.rs`, `DESCRIBED_VERSION` there, and the section on `kde-output-device`
in `docs/reference/capture-format.md` together. An event the new file adds does not build until the
dissector describes it.

## `kde-output-management-v2.xml`

The definition of `kde_output_management_v2`, `kde_output_configuration_v2` and `kde_mode_list_v2`, each
at version 22. KWin changes an output through them: A client builds a configuration that names an output
device and what to set on it, and asks for it to be applied. The types of `dsido output set` on KWin are
generated from this file by `wayland-scanner` (`src/dissect/output/kde_output_management_protocol.rs`),
with the device and mode types it refers to brought in from the file above. Only `dsido` reaches them.

| | |
|---|---|
| Project | plasma-wayland-protocols, of KDE |
| File | `src/protocols/kde-output-management-v2.xml` |
| Fetched from | <https://invent.kde.org/libraries/plasma-wayland-protocols/-/raw/c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e/src/protocols/kde-output-management-v2.xml> |
| Commit | `c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e`, the tag `v1.23.0`, committed 2026-09-24: The same commit the device definition is from |
| Fetched on | 2026-11-28 |
| SHA-256 | `93a796b716324e19224bd0fb2cb296aaff8b28df07506b648fad46ebb482bb1b` |
| License | MIT-CMU, by the `SPDX-License-Identifier` in the file's own header |

The file is byte for byte what that address served. Its header, which names the copyright holders and the
license, is intact. The last commit of the branch `master` to change the file is older than the tag
(`6e072eda6f6912a7c62ecb7fe275f18a15632e7a`, 2026-07-06), so the tag holds the newest version of it.

Why it is here and not taken from a crate: `wayland-protocols-plasma` 0.3.12 holds version 12 of this file
together with version 11 of the device file, and the two have to be of one release, since a configuration
names devices and modes by the objects of the other and the generated types of one refer to those of the
other. KWin 6.5.6 advertises the global at
version 16 and KWin 6.8.2 at version 22. The driver binds at what the compositor advertises and never
above 22.

The protocol has no request that tests a configuration. Its own description calls it "a desktop
environment implementation detail" and says: "Regular clients must not use this protocol. Backward
incompatible changes may be added without bumping the major version of the extension." That is why the driver binds no higher than the version this file
describes, and why what it sends is limited to the requests of version 1: `create_configuration`, `mode`,
`scale`, `transform`, `position`, `apply` and `destroy`.

To update it, fetch both files again at one tag, replace them whole, and change the two tables here, the
doc comment of `src/dissect/output/kde_output_management.rs` and `MANAGEMENT_VERSION` there together. A
test in that file holds the version in the definition to the constant.

## Licenses

`LICENSES/MIT-CMU.txt` is the text of the license, as plasma-wayland-protocols carries it at the same
commit (`LICENSES/MIT-CMU.txt`). It allows use, copying, modification and distribution for any purpose and
without fee, provided the copyright notice is in all copies and the notice and the permission text are in
the supporting documentation, and provided the holders' names are not used in advertising without written
permission. The copyright notices are the `SPDX-FileCopyrightText` lines in the file's header.

This project's own code is licensed `MIT OR Apache-2.0`. The two files above stay under MIT-CMU: Each is
distributed beside the project's code, unchanged and with its notice, which both of the project's licenses
and MIT-CMU allow. Code generated from them at build time is in the built programs, and the notice and the
license text travel with the sources in this directory. The copyright notices of each are the
`SPDX-FileCopyrightText` lines in its own header.
