#!/usr/bin/env python3
"""Write the capture fixtures under tests/fixtures/captures/.

Each fixture is a capture as `dsisee observe` writes it, authored by hand
below: the desktops, versions, globals and identifiers are made up to be
realistic, and none belongs to a real machine. The script only spares typing
the envelope and the record wrapper again for every record. Run it from the
repository root after changing a fixture's content here:

    python3 scripts/make-capture-fixtures.py

The capture format these follow is docs/reference/capture-format.md.
"""

import hashlib
import json
import pathlib

OUT = pathlib.Path(__file__).resolve().parent.parent / "tests" / "fixtures" / "captures"

NO_GATES = {"permission_dialog": False, "needs_privilege": False, "side_effects": False}
DIALOG_GATE = {"permission_dialog": True, "needs_privilege": False, "side_effects": False}

CHANGES = {"permission_dialog": False, "needs_privilege": False, "side_effects": True}

# mechanism id -> (finding prefix, function, transport, observability, gates)
DISSECTORS = {
    "compositor-identity": ("session.compositor", "session", "host", "polled", NO_GATES),
    "libei-install": ("input.libei_install", "input", "host", "polled", NO_GATES),
    "kernel-input": ("input.kernel_input", "input", "host", "polled", NO_GATES),
    "logind": ("session.logind", "session", "dbus", "polled", NO_GATES),
    "wayland-registry": ("protocols.wayland_registry", "protocols", "wayland", "first-party", NO_GATES),
    "portal": ("protocols.portal", "protocols", "dbus", "polled", NO_GATES),
    "pipewire-graph": ("capture.pipewire_graph", "capture", "program", "polled", NO_GATES),
    "pipewire-profiler": ("capture.pipewire_profiler", "capture", "program", "passive-evented", NO_GATES),
    "ext-image-copy": ("capture.ext_image_copy", "capture", "wayland", "first-party", NO_GATES),
    "wlr-screencopy": ("capture.wlr_screencopy", "capture", "wayland", "first-party", NO_GATES),
    "portal-screencast": ("capture.portal_screencast", "capture", "pipewire", "first-party",
                          DIALOG_GATE),
    "eis": ("input.eis", "input", "libei", "first-party", DIALOG_GATE),
    "ext-data-control": ("clipboard.ext_data_control", "clipboard", "wayland", "first-party",
                         NO_GATES),
    "wlr-data-control": ("clipboard.wlr_data_control", "clipboard", "wayland", "first-party",
                         NO_GATES),
    "portal-clipboard": ("clipboard.portal", "clipboard", "dbus", "first-party", DIALOG_GATE),
    "wayland-outputs": ("output.wayland", "outputs", "wayland", "polled", NO_GATES),
    "wlr-output-management": ("output.wlr_output_management", "outputs", "wayland", "polled",
                              NO_GATES),
    "mutter-display-config": ("output.mutter_display_config", "outputs", "dbus", "polled",
                              NO_GATES),
    "kde-output-device": ("output.kde_output_device", "outputs", "wayland", "polled", NO_GATES),
    "kscreen": ("output.kscreen", "outputs", "dbus", "polled", NO_GATES),
    "remote-desktop-interface": ("session.remote_desktop_interface", "session", "dbus", "polled",
                                 NO_GATES),
    # What dsido runs. Each changes the machine, and says so in its gates.
    "set-wlr-data-control": ("clipboard.set_wlr_data_control", "clipboard", "wayland",
                             "first-party", CHANGES),
    "set-wlr-output": ("output.set_wlr_output", "outputs", "wayland", "first-party", CHANGES),
    "set-mutter-display-config": ("output.set_mutter_display_config", "outputs", "dbus",
                                  "first-party", CHANGES),
    "set-kde-output": ("output.set_kde_output", "outputs", "wayland", "first-party", CHANGES),
    # The two audio streams: One listens, and one plays, which makes a sound.
    "audio-monitor-stream": ("audio.monitor_stream", "audio", "pipewire", "first-party", NO_GATES),
    "play-audio-marker": ("audio.play_marker", "audio", "pipewire", "first-party", CHANGES),
    # Input to pixels: The injector, the witness window, and the window that
    # animates the screen, which changes what the screen shows.
    "inject-wlr": ("input.inject_wlr", "input", "wayland", "first-party", CHANGES),
    "inject-kernel": ("input.inject_kernel", "input", "kernel", "first-party",
                      {"permission_dialog": False, "needs_privilege": True, "side_effects": True}),
    "inject-eis": ("input.inject_eis", "input", "libei", "first-party",
                   {"permission_dialog": True, "needs_privilege": False, "side_effects": True}),
    "input-witness": ("input.witness", "input", "wayland", "first-party", NO_GATES),
    "animate-screen": ("capture.animate_screen", "capture", "wayland", "first-party", CHANGES),
    # A long run and a load: The machine's state as /proc gave it, and the
    # two loads dsido makes, which change the machine.
    "machine-state": ("machine.state", "machine", "host", "polled", NO_GATES),
    "load-cpu": ("machine.load_cpu", "machine", "host", "first-party", CHANGES),
    "session-state": ("session.state", "session", "dbus", "polled", NO_GATES),
    "inhibit-idle": ("session.inhibit_idle", "session", "dbus", "first-party", CHANGES),
    "load-memory": ("machine.load_memory", "machine", "host", "first-party", CHANGES),
}

NO_WAYLAND = "it needs a Wayland display socket, and this session has none"
DIALOG_SKIPPED = "it shows a permission dialog; pass --allow-dialogs to run it"


# ── Native values, as the record format tags them ───────────────────────────

def s(text):
    return {"str": text}


def u32(n):
    return {"u32": n}


def u64(n):
    return {"u64": n}


def i32(n):
    return {"i32": n}


def b(flag):
    return {"bool": flag}


def lst(items):
    return {"list": items}


def m(*pairs):
    return {"map": [[key, value] for key, value in pairs]}


def not_read(reason):
    return m(("not_read", s(reason)))


def enumerated(raw, name=None):
    """A number of an enumeration: `raw`, and `name` when the protocol has one."""
    pairs = [("raw", u32(raw))]
    if name is not None:
        pairs.append(("name", s(name)))
    return m(*pairs)


def bitmask(raw, table):
    """A set of bits: `raw`, the names of the set bits, and any bit with no name."""
    known = 0
    for bit, _ in table:
        known |= bit
    pairs = [("raw", u32(raw)), ("names", lst([s(name) for bit, name in table if raw & bit]))]
    if raw & ~known:
        pairs.append(("unnamed_bits", u32(raw & ~known)))
    return m(*pairs)


SOURCE_TYPES = [(1, "monitor"), (2, "window"), (4, "virtual")]
CURSOR_MODES = [(1, "hidden"), (2, "embedded"), (4, "metadata")]
DEVICE_TYPES = [(1, "keyboard"), (2, "pointer"), (4, "touchscreen")]

# interface short name -> property -> the names of its bits
BITMASK_PROPERTIES = {
    "ScreenCast": {"AvailableSourceTypes": SOURCE_TYPES, "AvailableCursorModes": CURSOR_MODES},
    "RemoteDesktop": {"AvailableDeviceTypes": DEVICE_TYPES},
    "InputCapture": {"SupportedCapabilities": DEVICE_TYPES},
}


def from_json(value):
    """A JSON value as the dissectors record one: key order and number kind kept."""
    if value is None:
        return "null"
    if isinstance(value, bool):
        return b(value)
    if isinstance(value, int):
        return u64(value) if value >= 0 else {"i64": value}
    if isinstance(value, float):
        return {"f64": value}
    if isinstance(value, str):
        return s(value)
    if isinstance(value, list):
        return lst([from_json(item) for item in value])
    return m(*[(key, from_json(item)) for key, item in value.items()])


OP = {"op": {"initiative": "protocol_push"}}


class Capture:
    """A capture being written. Time moves forward as records are added."""

    def __init__(self, host, machine_id, boot_id, start_ns, timestamp):
        self.host = host
        self.machine_id = machine_id
        self.boot_id = boot_id
        self.now = start_ns
        self.start = start_ns
        self.timestamp = timestamp
        self.environment = None
        self.dissectors = []
        self.records = []
        self._open = None
        # Whether the header says if buffers' pixels were read. The fixtures
        # of builds before pixel reading leave it out, as those builds did.
        self.says_pixel_reading = False
        # The POSIX clock id the instrument stamps with, which the header
        # records. The fixtures of builds before it was recorded leave it
        # out, as those builds did, and no time of a compositor's is set
        # against an arrival of theirs.
        self.instrument_clock_id = None

    def tick(self, ns):
        self.now += ns
        return self.now

    def stamp(self, role, value=None, clock="instrument_arrival"):
        return {"clock": clock, "value_ns": self.now if value is None else value, "role": role}

    def begin(self, mechanism):
        self.tick(40_000)
        self._open = (mechanism, self.now, len(self.records))

    def record(self, member, payload, kind="snapshot", advance=20_000, stamps=None,
               batch_ref=None, correlation=None, resource=None):
        mechanism = self._open[0]
        self.tick(advance)
        self.records.append({
            "mechanism_id": mechanism,
            "finding_prefix": DISSECTORS[mechanism][0],
            "member": member,
            "kind": kind,
            "stamps": stamps if stamps is not None else [self.stamp("observed")],
            "instrument_arrival_ns": self.now,
            "batch_ref": batch_ref,
            "correlation": correlation,
            "resource": resource,
            "payload": payload,
        })

    def end(self, status="ran", detail=None, advance=30_000):
        mechanism, begun, first = self._open
        self.tick(advance)
        self._outcome(mechanism, status, len(self.records) - first, detail, {
            "start": self.stamp("dissector_start", begun),
            "end": self.stamp("dissector_end"),
            "spans_two_clocks": False,
            "uncertainty_ns": None,
        })
        self._open = None

    def not_run(self, mechanism, status, detail):
        self._outcome(mechanism, status, 0, detail, None)

    def _outcome(self, mechanism, status, count, detail, took):
        prefix, function, transport, observability, gates = DISSECTORS[mechanism]
        self.dissectors.append({
            "mechanism_id": mechanism,
            "finding_prefix": prefix,
            "function": function,
            "transport": transport,
            "observability": observability,
            "gates": gates,
            "status": status,
            "record_count": count,
            "detail": detail,
            "took": took,
        })

    def write(self, name, cpu_ns, tool="dsisee"):
        self.tick(25_000)
        document = {
            "schema_version": "v1",
            "tool": tool,
            "tool_version": "0.1.0",
            "timestamp": self.timestamp,
            "host": self.host,
            "clock": self.clock(),
            "window": {
                "start": self.stamp("capture_start", self.start),
                "end": self.stamp("capture_end"),
                "spans_two_clocks": False,
                "uncertainty_ns": None,
            },
            "instrument": self.instrument(cpu_ns),
            "environment": self.environment,
            "dissectors": self.dissectors,
            "records": self.records,
        }
        OUT.mkdir(parents=True, exist_ok=True)
        (OUT / name).write_text(json.dumps(document, indent=2) + "\n")

    def write_stream(self, name, cpu_ns, asked, ended="ran_its_length", closed=True, torn=False,
                     tool="dsisee"):
        """Write the capture as a stream, the form a run with --soak writes: One line
        for the header, one for each record, and one that closes it. `closed` False
        leaves the closing line out, as a run that was killed does, and `torn` ends
        the file in half a line."""
        self.tick(25_000)
        window = {
            "start": self.stamp("capture_start", self.start),
            "end": self.stamp("capture_end"),
            "spans_two_clocks": False,
            "uncertainty_ns": None,
        }
        lines = [json.dumps({"schema_version": "v1", "opened": {
            "tool": tool,
            "tool_version": "0.1.0",
            "host": self.host,
            "clock": self.clock(),
            "started": window["start"],
            "environment": self.environment,
            "soak": asked,
        }}, separators=(",", ":"))]
        lines += [json.dumps({"record": record}, separators=(",", ":"))
                  for record in self.records]
        written = sum(len(line.encode()) + 1 for line in lines)
        if closed:
            lines.append(json.dumps({"closed": {
                "timestamp": self.timestamp,
                "window": window,
                "instrument": self.instrument(cpu_ns),
                "dissectors": self.dissectors,
                "ended": ended,
                "records_written": len(self.records),
                "bytes_written": written,
            }}, separators=(",", ":")))
        text = "\n".join(lines) + "\n"
        if torn:
            text += '{"record":{"mechanism_id":"wlr-screencopy","finding_pre'
        OUT.mkdir(parents=True, exist_ok=True)
        (OUT / name).write_text(text)

    def clock(self):
        named = {"machine_id": self.machine_id, "boot_id": self.boot_id}
        if self.instrument_clock_id is not None:
            named["instrument_clock_id"] = self.instrument_clock_id
        return named

    def instrument(self, cpu_ns):
        """The instrument's cost. The pixel reading part is added up from the
        `marker_read` records, as the build that writes a capture adds it up."""
        cost = {"process_cpu_ns": cpu_ns}
        if not self.says_pixel_reading:
            return cost
        reads = [r for r in self.records if r["member"] == "marker_read"]
        fields = [dict(r["payload"]["map"]) for r in reads]
        unread = sum(1 for f in fields if f["outcome"] == s("not_read"))
        cost["pixel_reading"] = {
            "on": bool(reads) or any(r["member"] == "pixel_reading" for r in self.records),
            "buffers_searched": len(reads) - unread,
            "buffers_not_read": unread,
            "bytes_copied": sum(f["bytes_copied"]["u64"] for f in fields),
            "read_ns": sum(r["stamps"][1]["value_ns"] - r["stamps"][0]["value_ns"] for r in reads),
        }
        return cost


# ── The dissectors' records ─────────────────────────────────────────────────

def identity(c, desktop, session_type, display, process, versions, uid=1000):
    """`versions` is a list of (compositor, command, answers_for, output or None, reason)."""
    c.begin("compositor-identity")
    for name, value in (("XDG_CURRENT_DESKTOP", desktop), ("XDG_SESSION_TYPE", session_type),
                        ("WAYLAND_DISPLAY", display)):
        c.record("environment_variable", m(
            ("name", s(name)),
            ("value", s(value) if value is not None else not_read("the variable is not set")),
            ("source", s("environment variable of this process")),
        ), advance=4_000)
    source = s("SO_PEERCRED of the Wayland socket, then /proc/<pid>/comm and /proc/<pid>/exe")
    if process is None:
        c.record("compositor_process", m(
            ("source", source),
            ("process", not_read("not available: no Wayland display: WAYLAND_DISPLAY is not set")),
        ))
    else:
        pid, name, executable = process
        c.record("compositor_process", m(
            ("source", source),
            ("socket", s(f"/run/user/{uid}/{display}")),
            ("pid", i32(pid)),
            ("uid", u32(uid)),
            ("name", s(name)),
            ("executable", s(executable)),
        ))
    if isinstance(versions, str):
        c.record("compositor_version", m(("raw_output", not_read(versions))))
    else:
        for compositor, command, answers_for, output, reason in versions:
            fields = [
                ("compositor", s(compositor)),
                ("selected_by", s("the name of the process on the Wayland socket")),
                ("command", s(command)),
                ("answers_for", s(answers_for)),
                ("raw_output", s(output) if output is not None else not_read(reason)),
            ]
            if output is not None and output.startswith("{"):
                answer = json.loads(output)
                fields.append(("version", m(*[
                    (name, s(answer[name]) if isinstance(answer[name], str) else u64(answer[name]))
                    for name in ("human_readable", "variant", "major", "minor", "patch")
                    if name in answer
                ])))
            c.record("compositor_version", m(*fields), advance=6_000_000)
    c.end()


def kernel_input(c, uinput, runs_as=(1000, 1000, (4, 24, 27, 995, 1000)), more_devices=()):
    """What the kernel input dissector reads. `uinput` is (mode, uid, gid) of
    /dev/uinput, or None on a machine that has no such node. `runs_as` is the
    instrument's effective user, group and groups, and `more_devices` follow
    the three every machine here has."""
    c.begin("kernel-input")
    node = [("path", s("/dev/uinput")), ("present", b(uinput is not None))]
    if uinput is not None:
        mode, uid, gid = uinput
        node += [("mode", s(mode)), ("uid", u32(uid)), ("gid", u32(gid))]
    c.record("uinput_node", m(*node), advance=40_000)
    c.record("instrument_user", m(
        ("effective_uid", u32(runs_as[0])),
        ("effective_gid", u32(runs_as[1])),
        ("groups", lst([u32(group) for group in runs_as[2]])),
    ), advance=30_000)
    devices = [
        ("Power Button", "0019", "0001", "LNXPWRBN/button/input0",
         "/devices/LNXSYSTM:00/LNXPWRBN:00/input/input0", ["kbd", "event0"]),
        ("AT Translated Set 2 keyboard", "0011", "0001", "isa0060/serio0/input0",
         "/devices/platform/i8042/serio0/input/input2", ["sysrq", "kbd", "event2", "leds"]),
        ("Example Optical Mouse", "0003", "c077", "usb-0000:00:14.0-2/input0",
         "/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/0003:046D:C077.0001/input/input5",
         ["mouse0", "event5"]),
    ] + list(more_devices)
    for name, bus, product, phys, sysfs, handlers in devices:
        c.record("input_device", m(
            ("name", s(name)),
            ("bus", s(bus)),
            ("vendor", s("0001" if bus != "0003" else "046d")),
            ("product", s(product)),
            ("version", s("0100")),
            ("phys", s(phys)),
            ("sysfs", s(sysfs)),
            ("handlers", lst([s(handler) for handler in handlers])),
            ("virtual", b(False)),
        ), advance=0)
    c.end()


# A uinput node the group `input` may write, and the user is in that group.
UINPUT_FOR_GROUP = ("0660", 0, 995)


def libei_install(c, development, runtime, uinput=UINPUT_FOR_GROUP):
    """`development` maps library -> version or None; `runtime` maps library -> file version or None.
    The kernel input dissector runs after this one, so its records follow."""
    libei_install_only(c, development, runtime)
    kernel_input(c, uinput)


def libei_install_only(c, development, runtime):
    c.begin("libei-install")
    for library in ("libei", "libeis"):
        module = f"{library}-1.0"
        version = development.get(library)
        c.record("development_package", m(
            ("library", s(library)),
            ("command", s(f"pkg-config --modversion {module}")),
            ("version", s(version) if version else not_read(
                f"`pkg-config` exited with status 1: Package {module} was not found in the "
                "pkg-config search path.")),
            ("caveat", s("development package version: what is installed for building against, "
                         "which is not necessarily the library a compositor has loaded")),
        ), advance=9_000_000)
        full = runtime.get(library)
        if full is None:
            c.record("runtime_library", m(
                ("library", s(library)),
                ("found", b(False)),
                ("searched", lst([s("/usr/lib"), s("/usr/lib64"), s("/usr/local/lib")])),
            ))
            continue
        for file_version in ("1", full):
            c.record("runtime_library", m(
                ("library", s(library)),
                ("found", b(True)),
                ("path", s(f"/usr/lib/x86_64-linux-gnu/{library}.so.{file_version}")),
                ("soname_version", s("1")),
                ("library_version", s(full) if file_version == full else not_read(
                    "the file name states only the soname version")),
                ("source", s("file name in a library directory")),
            ), advance=3_000)
    c.end()


def logind(c, sessions):
    """Each session: (id, uid, user, seat, path tail, active, state, locked, type, class)."""
    c.begin("logind")
    for index, (sid, uid, user, seat, tail, active, state, locked, kind, cls) in enumerate(sessions):
        c.record("session_state", m(
            ("session_id", s(sid)),
            ("uid", u32(uid)),
            ("user", s(user)),
            ("seat", s(seat)),
            ("object_path", s(f"/org/freedesktop/login1/session/{tail}")),
            ("active", b(active)),
            ("state", s(state)),
            ("idle_hint", b(False)),
            ("locked_hint", b(locked)),
            ("type", s(kind)),
            ("class", s(cls)),
        ), advance=1_100_000, resource={"kind": "session", "id": index, "phase": "updated"})
    c.end()


def registry(c, globals_):
    c.begin("wayland-registry")
    c.tick(600_000)
    arrival = c.now
    for name, (interface, version) in enumerate(globals_, start=1):
        c.record("wl_registry.global", m(
            ("name", u32(name)),
            ("interface", s(interface)),
            ("version", u32(version)),
        ), kind="event", advance=0, stamps=[c.stamp("observed", arrival)],
            resource={"kind": "global", "id": name, "phase": "created"})
    c.end()


DBUS_INTERFACES = [
    "org.freedesktop.DBus.Properties",
    "org.freedesktop.DBus.Introspectable",
    "org.freedesktop.DBus.Peer",
]


def portal(c, owner, interfaces, properties, bus_backends, descriptors, activatable=None):
    """`interfaces`: (short name, version). `properties`: short name -> pairs.
    `activatable`: For a frontend nobody owns, whether the bus lists the name
    among those it can start a program for."""
    c.begin("portal")
    frontend = [
        ("bus_name", s("org.freedesktop.portal.Desktop")),
        ("has_owner", b(owner is not None)),
        ("owner", s(owner) if owner else "null"),
    ]
    if owner is None:
        frontend.append(("activatable", b(activatable)))
    c.record("frontend", m(*frontend), advance=900_000)
    if owner:
        for interface in DBUS_INTERFACES:
            c.record("interface", m(("interface", s(interface))), advance=2_000)
        for short, version in interfaces:
            c.record("interface", m(
                ("interface", s(f"org.freedesktop.portal.{short}")),
                ("version", u32(version)),
            ), advance=240_000)
        for short, pairs in properties.items():
            fields = [
                ("interface", s(f"org.freedesktop.portal.{short}")),
                ("properties", m(*pairs)),
            ]
            named = [(name, bitmask(value["u32"], BITMASK_PROPERTIES[short][name]))
                     for name, value in pairs if name in BITMASK_PROPERTIES.get(short, {})]
            if named:
                fields.append(("bitmasks", m(*named)))
            c.record("properties", m(*fields), advance=310_000)
    for bus_name, backend_owner in bus_backends:
        c.record("backend", m(
            ("source", s("bus_name")),
            ("bus_name", s(f"org.freedesktop.impl.portal.{bus_name}")),
            ("owner", s(backend_owner)),
        ), advance=180_000)
    for path, dbus_name, portal_interfaces, use_in in descriptors:
        c.record("backend", m(
            ("source", s("portal_file")),
            ("path", s(path)),
            ("DBusName", s(f"org.freedesktop.impl.portal.{dbus_name}")),
            ("Interfaces", lst([s(f"org.freedesktop.impl.portal.{i}") for i in portal_interfaces])),
            ("UseIn", lst([s(d) for d in use_in])),
        ), advance=90_000)
    c.end()


def pipewire_graph(c, version, user, host, nodes):
    c.begin("pipewire-graph")
    c.tick(8_500_000)
    arrival = c.now
    stamps = [c.stamp("observed", arrival)]
    c.record("core_version", m(
        ("version", s(version)),
        ("source", s("info.version of the core object in pw-dump")),
    ), advance=0, stamps=stamps)
    core = {
        "id": 0, "type": "PipeWire:Interface:Core", "version": 4, "permissions": ["r", "x", "m"],
        "info": {
            "cookie": 2871340915, "user-name": user, "host-name": host, "version": version,
            "name": "pipewire-0", "change-mask": ["props"],
            "props": {"application.name": "pipewire", "core.daemon": True,
                      "core.name": "pipewire-0", "default.clock.quantum": 1024,
                      "default.clock.rate": 48000, "object.id": 0, "object.serial": 0},
        },
    }
    for obj in [core] + nodes:
        c.record(obj["type"], from_json(obj), advance=0, stamps=stamps,
                 resource={"kind": "object", "id": obj["id"], "phase": "updated"})
    c.end()


def node(node_id, name, media_class, state, extra=None):
    props = {"node.name": name, "media.class": media_class, "object.id": node_id,
             "object.serial": node_id + 40}
    props.update(extra or {})
    return {
        "id": node_id, "type": "PipeWire:Interface:Node", "version": 3,
        "permissions": ["r", "w", "x", "m"],
        "info": {"max-input-ports": 64, "max-output-ports": 0,
                 "change-mask": ["input-ports", "output-ports", "state", "props"],
                 "n-input-ports": 2, "n-output-ports": 0, "state": state, "error": None,
                 "props": props},
    }


def profiler(c, cycles, driver=(48, "alsa_output.pci-0000_00_1f.3.analog-stereo"),
             follower=(71, "example-player"), base=900_000_000_000, period=21_333_333, xruns=0):
    """`cycles` driver cycles of the given period, on the clock PipeWire reports."""
    c.begin("pipewire-profiler")
    kernel = lambda role, value: c.stamp(role, value, clock="kernel_monotonic")
    for cycle in range(cycles):
        signal = base + cycle * period
        c.tick(period)
        c.record("profiler.info", from_json(
            {"type": "info", "count": cycle + 1, "cpu_load0": 0.021, "cpu_load1": 0.018,
             "cpu_load2": 0.017}), kind="event", advance=0, stamps=[])
        entry = {"type": "driver", "id": driver[0], "name": driver[1], "prev": signal - period,
                 "signal": signal, "awake": signal + 41_000, "finish": signal + 290_000,
                 "status": "ok", "latency": "0/0", "xrun_count": xruns}
        c.record("profiler.driver", from_json(entry), kind="event", advance=0,
                 stamps=[kernel(role, entry[role]) for role in ("prev", "signal", "awake", "finish")],
                 resource={"kind": "node", "id": driver[0], "phase": "updated"})
        entry = {"type": "follower", "id": follower[0], "name": follower[1],
                 "prev": signal - period + 60_000, "signal": signal + 52_000,
                 "awake": signal + 118_000 + cycle * 3_000, "finish": signal + 610_000,
                 "status": "ok", "latency": "0/0", "xrun_count": 0}
        c.record("profiler.follower", from_json(entry), kind="event", advance=0,
                 stamps=[kernel(role, entry[role]) for role in ("prev", "signal", "awake", "finish")],
                 resource={"kind": "node", "id": follower[0], "phase": "updated"})
    c.tick(max(0, 2_000_000_000 - cycles * period))
    c.end()


def ext_image_copy(c, output_global, output_name, width, height, frames, presented_at,
                   wait_ns=15_900_000):
    """`frames` ready frames. `presented_at` is on the compositor's clock, in seconds,
    which the protocol names as the monotonic clock: Each time has to come before
    the arrival of the record that carries it, as a real one does.
    `wait_ns` is how long the first frame takes from its request to its transform."""
    c.begin("ext-image-copy")
    session = {"kind": "session", "id": 0, "phase": "updated"}
    out = {"kind": "output", "id": output_global, "phase": "updated"}
    c.record("wl_output.name", m(("name", s(output_name))), kind="event", advance=700_000,
             resource=out)
    c.record("wl_output.description", m(("description", s(f"Example Display 27 ({output_name})"))),
             kind="event", advance=1_000, resource=out)
    c.record("create_source", m(
        ("output_global", u32(output_global)), ("output_name", s(output_name)),
    ), kind=OP, advance=90_000)
    c.records[-1]["stamps"] = [c.stamp("requested")]
    c.record("buffer_size", m(("width", u32(width)), ("height", u32(height))), kind="event",
             advance=350_000, correlation={"id": 0}, resource=session)
    c.record("shm_format", m(("format", s("Xrgb8888"))), kind="event", advance=1_000,
             correlation={"id": 0}, resource=session)
    c.record("done", m(), kind="event", advance=1_000, correlation={"id": 0},
             resource={"kind": "session", "id": 0, "phase": "created"})
    c.record("create_buffer", m(
        ("width", u32(width)), ("height", u32(height)), ("stride", u32(width * 4)),
        ("format", s("Xrgb8888")),
    ), kind=OP, advance=2_400_000)
    c.records[-1]["stamps"] = [c.stamp("requested")]
    for serial in range(frames):
        frame = {"kind": "frame", "id": serial, "phase": "updated"}
        about = {"batch_ref": serial, "correlation": {"id": serial}, "resource": frame}
        c.record("capture", m(), kind=OP, advance=120_000, batch_ref=serial,
                 correlation={"id": serial},
                 resource={"kind": "frame", "id": serial, "phase": "created"})
        c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("transform", m(("transform", s("Normal"))), kind="event",
                 advance=wait_ns + serial * 310_000, **about)
        c.record("damage", m(("x", i32(0)), ("y", i32(0)), ("width", i32(width)),
                             ("height", i32(height))), kind="event", advance=2_000, **about)
        nanos = 416_000_000 + serial * 16_666_667
        c.record("presentation_time", m(
            ("tv_sec_hi", u32(0)), ("tv_sec_lo", u32(presented_at)), ("tv_nsec", u32(nanos)),
        ), kind="event", advance=2_000, **about,
            stamps=[c.stamp("presentation", presented_at * 1_000_000_000 + nanos,
                            clock="compositor_monotonic")])
        c.record("ready", m(), kind="event", advance=3_000, **about)
    c.end()


NO_SCREENCOPY = "the compositor does not advertise zwlr_screencopy_manager_v1"


def wlr_screencopy(c, output_global, output_name, width, height, frames, presented_at,
                   first=0, alone=True):
    """`frames` ready frames through wlr-screencopy. The first is copied at once and
    the rest wait for damage. `presented_at` is on the compositor's clock, in seconds.
    `first` is the number of the first frame, and `alone` False leaves the dissector's
    beginning and end to the caller, which is how the frames of a second output follow
    those of the first in one capture."""
    if alone:
        c.begin("wlr-screencopy")
        out = {"kind": "output", "id": output_global, "phase": "updated"}
        c.record("wl_output.name", m(("name", s(output_name))), kind="event", advance=700_000,
                 resource=out)
        c.record("wl_output.description",
                 m(("description", s(f"Example Display 27 ({output_name})"))),
                 kind="event", advance=1_000, resource=out)
    for serial in range(first, first + frames):
        frame = {"kind": "frame", "id": serial, "phase": "updated"}
        about = {"batch_ref": serial, "correlation": {"id": serial}, "resource": frame}
        c.record("capture_output", m(
            ("output_global", u32(output_global)), ("output_name", s(output_name)),
            ("overlay_cursor", b(False)),
        ), kind=OP, advance=110_000, batch_ref=serial, correlation={"id": serial},
            resource={"kind": "frame", "id": serial, "phase": "created"})
        c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("buffer", m(("format", s("Xrgb8888")), ("width", u32(width)),
                             ("height", u32(height)), ("stride", u32(width * 4))),
                 kind="event", advance=310_000, **about)
        c.record("linux_dmabuf", m(("fourcc", u32(0x34325258)), ("width", u32(width)),
                                   ("height", u32(height))), kind="event", advance=1_000, **about)
        c.record("buffer_done", m(), kind="event", advance=1_000, **about)
        if serial == first:
            c.record("create_buffer", m(
                ("width", u32(width)), ("height", u32(height)), ("stride", u32(width * 4)),
                ("format", s("Xrgb8888")),
            ), kind=OP, advance=2_300_000)
            c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("copy" if serial == first else "copy_with_damage", m(), kind=OP,
                 advance=40_000, **about)
        c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("flags", m(("flags", s("Value(Flags(0x0))"))), kind="event",
                 advance=15_400_000 + serial * 290_000, **about)
        if serial > first:
            c.record("damage", m(("x", u32(0)), ("y", u32(0)), ("width", u32(width)),
                                 ("height", u32(height))), kind="event", advance=2_000, **about)
        nanos = 520_000_000 + serial * 16_666_667
        c.record("ready", m(
            ("tv_sec_hi", u32(0)), ("tv_sec_lo", u32(presented_at)), ("tv_nsec", u32(nanos)),
        ), kind="event", advance=3_000, **about)
        c.records[-1]["stamps"] = [
            c.stamp("observed"),
            c.stamp("presentation", presented_at * 1_000_000_000 + nanos,
                    clock="compositor_monotonic"),
        ]
    if alone:
        c.end()


def eis(c, phases, devices, resumed, ei_device_version=None):
    """`phases`: (name, awaits_person, length in ns). `devices`: (id, name, type, interfaces).
    `ei_device_version` is the version of each device's object, which a build
    from before the instrument sent `ei_device.ready` did not record: With it
    the devices carry it, and from version 3 on each is followed by the
    instrument's `device_ready_sent`."""
    c.begin("eis")
    found_before(c)
    for name, awaits_person, length in phases:
        begun = c.now
        c.tick(length)
        c.record(f"portal_{name}", m(("phase", s(name)), ("awaits_person", b(awaits_person))),
                 kind=OP, advance=0,
                 stamps=[c.stamp("phase_start", begun), c.stamp("phase_end")])
        c.tick(8_000)
    c.record("remote_desktop_version", m(("version", u32(2))), advance=5_000)
    seat = {"kind": "seat", "id": 0, "phase": "created"}
    c.record("seat_added", m(("name", s("default"))), kind="event", advance=1_800_000,
             resource=seat)
    c.record("seat_bound", m(("bound_capabilities", lst([s(cap) for cap in (
        "pointer", "pointer_absolute", "keyboard", "button", "scroll", "touch")]))),
        kind=OP, advance=60_000, resource={"kind": "seat", "id": 0, "phase": "updated"})
    all_interfaces = ("pointer", "pointer_absolute", "keyboard", "button", "scroll", "touch")
    for device_id, name, device_type, has in devices:
        described = [("name", s(name)), ("device_type", s(device_type))]
        if ei_device_version is not None:
            described.append(("ei_device_version", u32(ei_device_version)))
        described.append(("interfaces", m(*[(i, b(i in has)) for i in all_interfaces])))
        c.record("device_added", m(*described), kind="event", advance=900_000,
                 resource={"kind": "device", "id": device_id, "phase": "created"})
        if ei_device_version is not None and ei_device_version >= 3:
            requested = c.tick(6_000)
            c.tick(21_000)
            c.record("device_ready_sent", m(
                ("name", s(name)),
                ("request", s("ei_device.ready")),
                ("ei_device_version", u32(ei_device_version)),
            ), kind=OP, advance=0,
                stamps=[c.stamp("requested", requested), c.stamp("sent")],
                resource={"kind": "device", "id": device_id, "phase": "updated"})
    for serial in resumed:
        c.record("device_resumed", m(("serial", u64(serial))), kind="event", advance=400_000,
                 correlation={"id": serial})
    c.tick(5_000_000_000)
    c.end()


# ── The portal's screen cast, and the PipeWire stream it hands out ──────────

PROP_FLAGS = [(1, "READONLY"), (2, "HARDWARE"), (4, "HINT_DICT"), (8, "MANDATORY"),
              (16, "DONT_FIXATE")]
DATA_FLAGS = [(1, "READABLE"), (2, "WRITABLE"), (4, "DYNAMIC"), (8, "MAPPABLE")]
CHUNK_FLAGS = [(1, "CORRUPTED"), (2, "EMPTY")]
HEADER_FLAGS = [(1, "DISCONT"), (2, "CORRUPTED"), (4, "MARKER"), (8, "HEADER"), (16, "GAP"),
                (32, "DELTA_UNIT")]
DATA_TYPES = {1: "MemPtr", 2: "MemFd", 3: "DmaBuf"}
VIDEO_FORMATS = {7: "RGBx", 8: "BGRx", 11: "RGBA", 12: "BGRA"}
PARAM_IDS = {3: "EnumFormat", 4: "Format"}

MANDATORY = 8
DONT_FIXATE = 16
# DRM_FORMAT_MOD_INVALID: "the modifier is implicit".
MOD_INVALID = 0x00ffffffffffffff

NO_CLIENT = ("this build has no PipeWire client, which is the `pipewire` cargo feature and links "
             "libpipewire, so the stream was not connected to and no buffer was read")


def spa_id(raw, name=None):
    pairs = [("id", u32(raw))]
    if name is not None:
        pairs.append(("name", s(name)))
    return m(*pairs)


def spa_prop(key, key_name, value, flags=0):
    return m(("key", enumerated(key, key_name)), ("flags", bitmask(flags, PROP_FLAGS)),
             ("value", value))


def spa_choice(kind, kind_name, values):
    return m(("choice", enumerated(kind, kind_name)), ("flags", u32(0)), ("values", lst(values)))


def spa_long(value):
    return {"i64": value}


def spa_rectangle(width, height):
    return m(("width", u32(width)), ("height", u32(height)))


def spa_fraction(num, denom):
    return m(("num", u32(num)), ("denom", u32(denom)))


def spa_video_format(param, video_format, modifier, size, framerate, max_framerate=None):
    """A Format object as the POD parser records one. `modifier` is None, a
    number, or a list of numbers, which is an Enum choice of them."""
    properties = [
        spa_prop(1, "mediaType", spa_id(2, "video")),
        spa_prop(2, "mediaSubtype", spa_id(1, "raw")),
        spa_prop(0x20001, "format", spa_id(video_format, VIDEO_FORMATS[video_format])),
    ]
    if isinstance(modifier, list):
        properties.append(spa_prop(
            0x20002, "modifier",
            spa_choice(3, "Enum", [spa_long(value) for value in modifier]),
            MANDATORY | DONT_FIXATE))
    elif modifier is not None:
        properties.append(spa_prop(0x20002, "modifier", spa_long(modifier), MANDATORY))
    properties.append(spa_prop(0x20003, "size", spa_rectangle(*size)))
    properties.append(spa_prop(0x20004, "framerate", spa_fraction(*framerate)))
    if max_framerate is not None:
        properties.append(spa_prop(
            0x20005, "maxFramerate",
            spa_choice(1, "Range", [spa_fraction(*rate) for rate in max_framerate])))
    return m(("object_type", enumerated(0x40003, "Format")),
             ("object_id", enumerated(param, PARAM_IDS[param])),
             ("properties", lst(properties)))


def spa_negotiated_format(video_format, modifier, size, framerate, max_framerate):
    """The Format a stream's consumer is handed once the format is chosen.
    PipeWire writes it through SPA's filter, which makes a Choice of every
    property both sides named, and fixing the format turns each into a Choice
    of kind None whose first value is the value. `max_framerate` is the three
    values the range it came from leaves behind: Default, minimum, maximum."""
    def fixed(*values):
        return spa_choice(0, "None", list(values))

    properties = [
        spa_prop(1, "mediaType", fixed(spa_id(2, "video"))),
        spa_prop(2, "mediaSubtype", fixed(spa_id(1, "raw"))),
        spa_prop(0x20001, "format", fixed(spa_id(video_format, VIDEO_FORMATS[video_format]))),
    ]
    if modifier is not None:
        properties.append(spa_prop(0x20002, "modifier", fixed(spa_long(modifier)), MANDATORY))
    properties.append(spa_prop(0x20003, "size", fixed(spa_rectangle(*size))))
    properties.append(spa_prop(0x20004, "framerate", fixed(spa_fraction(*framerate))))
    properties.append(spa_prop(
        0x20005, "maxFramerate", fixed(*[spa_fraction(*rate) for rate in max_framerate])))
    return m(("object_type", enumerated(0x40003, "Format")),
             ("object_id", enumerated(4, PARAM_IDS[4])),
             ("properties", lst(properties)))


def spa_region(x, y, width, height):
    return m(("x", i32(x)), ("y", i32(y)), ("width", u32(width)), ("height", u32(height)))


def spa_cursor(at=(0, 0), named=True, hotspot=(4, 4), image=None):
    """A buffer's cursor metadata block. `named` False is a block whose id is
    0, SPA's "no cursor information here". `image` is, for a block that
    carries a bitmap, the name its hash is made of and how long the hashing
    took: The image itself is never in a capture."""
    pairs = [
        ("id", u32(1 if named else 0)),
        ("flags", u32(0)),
        ("position", m(("x", i32(at[0])), ("y", i32(at[1])))),
        ("hotspot", m(("x", i32(hotspot[0])), ("y", i32(hotspot[1])))),
        ("bitmap_offset", u32(28 if image is not None else 0)),
    ]
    if image is not None:
        name, took = image
        pairs.append(("bitmap", m(
            ("format", m(("raw", u32(11)), ("name", s("RGBA")))),
            ("width", u32(24)), ("height", u32(24)), ("stride", i32(96)), ("offset", u32(20)),
            ("image", m(("length", u64(96 * 24)),
                        ("sha256", s(hashlib.sha256(name.encode()).hexdigest())))),
            ("image_hashed_in_ns", u64(took)),
        )))
    return m(*pairs)


def spa_buffer(data_type, size, stride, seq, pts, damage=None, cursor=None, fd=31,
               data_flags=0, header_flags=0):
    """A dequeued buffer's payload: One data block, a header, and the damage
    and cursor metadata when given. `damage` is a list of (x, y, width, height);
    `cursor` is (x, y), with no new bitmap, or what `spa_cursor` takes."""
    metas = [("Header", m(
        ("flags", bitmask(header_flags, HEADER_FLAGS)),
        ("offset", u32(0)),
        ("pts", {"i64": pts}),
        ("dts_offset", {"i64": 0}),
        ("seq", u64(seq)),
    ))]
    if damage is not None:
        metas.append(("VideoDamage", lst([spa_region(*region) for region in damage])))
    if isinstance(cursor, dict):
        metas.append(("Cursor", spa_cursor(**cursor)))
    elif cursor is not None:
        metas.append(("Cursor", m(
            ("id", u32(1)),
            ("flags", u32(0)),
            ("position", m(("x", i32(cursor[0])), ("y", i32(cursor[1])))),
            ("hotspot", m(("x", i32(4)), ("y", i32(4)))),
            ("bitmap_offset", u32(0)),
        )))
    return m(
        ("datas", lst([m(
            ("type", enumerated(data_type, DATA_TYPES[data_type])),
            ("flags", bitmask(data_flags, DATA_FLAGS)),
            ("fd", {"i64": fd}),
            ("mapoffset", u32(0)),
            ("maxsize", u32(0 if data_type == 3 else size)),
            ("chunk", m(
                ("offset", u32(0)),
                ("size", u32(size)),
                ("stride", i32(stride)),
                ("flags", bitmask(0, CHUNK_FLAGS)),
            )),
        )])),
        ("metas", m(*metas)),
    )


def found_before(c):
    """How a dissector that opens a portal session found the portal before
    its first call: Running, so nothing was started."""
    c.record("frontend_before", m(
        ("bus_name", s("org.freedesktop.portal.Desktop")),
        ("had_owner", b(True)),
        ("start_requested", b(False)),
    ), advance=10_000)


PERSIST_MODES = {0: "do_not_persist", 1: "while_running", 2: "until_revoked"}


def token(length, sha256):
    """A restore token as a capture holds one: Its length and its hash."""
    return m(("length", u64(length)), ("sha256", s(sha256)))


def persistence(persist):
    """What a request says of persistence. `persist`: (persist mode, the token
    sent as (length, sha256) or nothing), or nothing for a session that asked
    for none."""
    mode, sent = persist or (0, None)
    pairs = [("persist_mode", enumerated(mode, PERSIST_MODES[mode])),
             ("restore_token_sent", b(sent is not None))]
    if sent is not None:
        pairs.append(("restore_token", token(*sent)))
    return pairs


def token_issued(c, issued, sent, at):
    """What became of the token Start answered with. `issued`: (length,
    sha256) or nothing."""
    pairs = [("issued", b(issued is not None))]
    if issued is not None:
        pairs.append(("restore_token", token(*issued)))
        if sent is not None:
            pairs.append(("same_as_sent", b(issued == sent)))
        pairs.append(("stored", b(True)))
    c.record("restore_token_issued", m(*pairs), advance=0, stamps=[c.stamp("observed", at)])


def cast_session(c, phases, version, types, cursor_mode, streams, session="screen_cast",
                 persist=None, issued=None, available=None):
    """The portal half of a screen cast, as the dissector writes it. The
    caller has begun the dissector and ends it. `phases`: (name, awaits_person,
    length in ns). `streams`: (node id, pairs of the properties the portal sent).
    `session`: The kind of session, `remote_desktop` being the one with
    devices and sources both. `persist`, `issued`: See `persistence` and
    `token_issued`. `available`: The portal's AvailableSourceTypes, for a
    session that read it."""
    found_before(c)
    combined = session == "remote_desktop"
    for name, awaits_person, length in phases:
        begun = c.now
        if name == "select_devices":
            c.record("devices_requested", m(
                ("types", bitmask(3, DEVICE_TYPES)), *persistence(persist),
            ), kind=OP, advance=0, stamps=[c.stamp("requested")])
        if name == "select_sources":
            c.record("sources_requested", m(
                ("types", bitmask(types, SOURCE_TYPES)),
                ("cursor_mode", enumerated(cursor_mode, dict(CURSOR_MODES)[cursor_mode])),
                ("multiple", b(False)),
                *([] if combined else persistence(persist)),
                ("session", s(session)),
            ), kind=OP, advance=0, stamps=[c.stamp("requested")])
        c.tick(length)
        ended = c.now
        c.record(f"portal_{name}", m(("phase", s(name)), ("awaits_person", b(awaits_person))),
                 kind=OP, advance=0,
                 stamps=[c.stamp("phase_start", begun), c.stamp("phase_end")])
        if name == "connect_portal":
            c.record("screen_cast_version", m(("version", u32(version))), advance=0)
        if name == "read_available_source_types":
            c.record("source_types_available", m(("types", bitmask(available, SOURCE_TYPES))),
                     advance=0)
        if name == "connect_remote_desktop":
            c.record("remote_desktop_version", m(("version", u32(2))), advance=0)
        if name == "start":
            for node_id, sent in streams:
                c.record("stream", m(("node_id", u32(node_id)), *sent), advance=0,
                         stamps=[c.stamp("observed", ended)],
                         resource={"kind": "stream", "id": node_id, "phase": "created"})
            if combined:
                c.record("devices_selected", m(
                    ("devices", bitmask(3, DEVICE_TYPES)),
                    ("connect_to_eis", not_read(
                        "ConnectToEIS was not called: This command reads the session's streams, "
                        "and `dsisee eis probe` is what opens a libei connection")),
                ), advance=0, stamps=[c.stamp("observed", ended)])
            if persist is not None:
                token_issued(c, issued, persist[1], ended)
        c.tick(8_000)
    c.record("pipewire_remote", m(("fd", {"opaque_res": {
        "kind": "live_handle", "meta": [["from", s("OpenPipeWireRemote")]]}})), advance=30_000)


def monitor_stream(node_id, position, size, mapping_id, serial):
    return (node_id, [
        ("id", s("0")),
        ("position", m(("x", i32(position[0])), ("y", i32(position[1])))),
        ("size", m(("width", i32(size[0])), ("height", i32(size[1])))),
        ("source_type", bitmask(1, SOURCE_TYPES)),
        ("mapping_id", s(mapping_id)),
        ("pipewire_serial", u64(serial)),
    ])


DRM_VENDORS = {0: "NONE", 1: "INTEL", 2: "AMD", 3: "NVIDIA"}
DRM_NAMES = {0: "DRM_FORMAT_MOD_LINEAR", MOD_INVALID: "DRM_FORMAT_MOD_INVALID"}


def drm_modifier(raw):
    """A DRM format modifier as a record describes one: The number, its vendor
    byte and value, and its name for the two every driver shares."""
    pairs = [("raw", u64(raw)), ("hex", s(hex(raw))),
             ("vendor", enumerated(raw >> 56, DRM_VENDORS.get(raw >> 56))),
             ("value", u64(raw & MOD_INVALID))]
    if raw in DRM_NAMES:
        pairs.append(("name", s(DRM_NAMES[raw])))
    return m(*pairs)


def modifiers_in(param):
    """The modifiers a parsed Format object names, each once and in order, and
    whether the property is fixed on one. None when it names none."""
    for prop in dict(param["map"])["properties"]["list"]:
        fields = dict(prop["map"])
        if dict(fields["key"]["map"])["raw"] != u32(0x20002):
            continue
        value = fields["value"]
        if "map" not in value:
            return [value["i64"]], True
        choice = dict(value["map"])
        values = [item["i64"] for item in choice["values"]["list"]]
        fixed = dict(choice["choice"]["map"])["raw"] == u32(0)
        listed = []
        for modifier in (values[:1] if fixed else values):
            if modifier not in listed:
                listed.append(modifier)
        return listed, fixed
    return None


def modifiers_offered(asked, accepted):
    """What a connection's record says of the modifiers it offered: What was
    asked, and each DMA-BUF format with its modifiers."""
    pairs = [("asked", s("list" if isinstance(asked, list) else asked))]
    if isinstance(asked, list):
        pairs.append(("asked_list", lst([drm_modifier(raw) for raw in asked])))
    by_format = []
    for param in accepted:
        listed = modifiers_in(param)
        if listed is None:
            continue
        video = dict(dict(dict(param["map"])["properties"]["list"][2]["map"])["value"]["map"])
        by_format.append(m(("format", m(("id", video["id"]), ("name", video["name"]))),
                           ("modifiers", lst([drm_modifier(raw) for raw in listed[0]]))))
    pairs.append(("offered", lst(by_format)))
    return m(*pairs)


WHERE_MAPPED_OR_HELPED = (
    "where the PipeWire client library mapped each buffer; a DMA-BUF it did not map, of a "
    "stream whose format is fixed on the linear modifier, through a read-only mapping the "
    "instrument's helper makes, with DMA_BUF_IOCTL_SYNC around the copy of its rows; any other "
    "buffer the library did not map is not read")
HELPER_PATH = "helper mmap, read-only, synced"
HELPED_MEMORY = (
    "DmaBuf, not mapped by the PipeWire client library; its producer's flags (READABLE, "
    "WRITABLE) do not name it mappable; modifier 0x0 (DRM_FORMAT_MOD_LINEAR); mapped read-only "
    "by the instrument's helper, with DMA_BUF_IOCTL_SYNC around the copy of its rows")
HELPER_REFUSED = "the instrument's DMA-BUF helper did not read it: "


def cast_pixel_reading(c, memory):
    """The record that says a screen cast's buffers are searched for markers."""
    c.record("pixel_reading", m(
        ("on", b(True)), ("looks_for", s("a screen marker in each buffer")),
        ("keeps", s("the counter decoded, the emitter, where the marker was found and a "
                    "confidence; no pixel")),
        ("memory", s(memory)),
    ), kind=OP, advance=30_000, stamps=[c.stamp("observed")])


def cast_marker_read(c, node_id, index, read, memory):
    """What a screen cast's reader made of one buffer's pixels, in the buffer's
    batch. `read`: (outcome, counter, ns the reading took, bytes copied, the
    reason of one not read, the read path or nothing)."""
    outcome, counter, took, copied, reason, path = read
    started = c.now + 9_000
    pairs = [("outcome", s(outcome))]
    if outcome == "decoded":
        pairs += [("counter", u32(counter)), ("emitter", s("animation")),
                  ("found_at", m(("x", u32(24)), ("y", u32(24)), ("width", u32(168)),
                                 ("height", u32(168)))),
                  ("confidence", {"f64": 1.0}), ("orientation", s("as_stored"))]
    elif outcome == "not_read":
        pairs += [("reason", s(reason))]
    pairs.append(("memory", s(memory)))
    if path is not None:
        pairs.append(("read_path", s(path)))
    pairs += [("pixel_format", s("BGRx")), ("bytes_copied", u64(copied))]
    c.now = started + took
    c.record("marker_read", m(*pairs), kind="derived", advance=0, batch_ref=index,
             resource={"kind": "stream", "id": node_id, "phase": "updated"},
             stamps=[c.stamp("read_started", started), c.stamp("observed")])


def cast_stream(c, node_id, accepted, offered, chosen, buffers, asked="auto", reads=None,
                memory=None):
    """The PipeWire half, as a build with a PipeWire client writes it.
    `accepted`, `offered`: Parsed formats. `buffers`: (ns since the one before,
    pts on the compositor's clock, payload). `asked` is what the command said
    of modifiers: A word, or the list it named. `reads` is, for a capture that
    read markers, what was read of each buffer (see `cast_marker_read`), and
    `memory` the words for the memory they were in."""
    stream = {"kind": "stream", "id": node_id, "phase": "updated"}
    c.record("stream_connect", m(("node_id", u32(node_id)), ("accepted_formats", lst(accepted)),
                                 ("modifiers", modifiers_offered(asked, accepted))),
             kind=OP, advance=400_000, stamps=[c.stamp("requested", c.now + 400_000)],
             resource=stream)
    for index, param in enumerate(offered):
        pairs = [("id", enumerated(3, "EnumFormat")), ("index", u32(index)), ("param", param)]
        listed = modifiers_in(param)
        if listed is not None:
            pairs.append(("modifiers", lst([drm_modifier(raw) for raw in listed[0]])))
        c.record("node_param", m(*pairs), kind="event", advance=150_000, resource=stream)
    for old, new, advance in (("unconnected", "connecting", 90_000),
                              ("connecting", "paused", 2_600_000)):
        c.record("state_changed", m(("old", s(old)), ("new", s(new))), kind="event",
                 advance=advance, resource=stream)
    pairs = [("id", enumerated(4, "Format")), ("param", chosen)]
    fixed = modifiers_in(chosen)
    if fixed is not None:
        pairs.append(("modifier", m(("fixated", b(fixed[1])),
                                    ("values", lst([drm_modifier(raw) for raw in fixed[0]])))))
    c.record("param_changed", m(*pairs), kind="event", advance=700_000, resource=stream)
    c.record("state_changed", m(("old", s("paused")), ("new", s("streaming"))), kind="event",
             advance=1_900_000, resource=stream)
    for index, (since, pts, payload) in enumerate(buffers):
        c.tick(since)
        c.record("buffer", payload, kind="event", advance=0, batch_ref=index, resource=stream,
                 stamps=[c.stamp("observed"), c.stamp("pts", pts, "compositor_monotonic")])
        if reads is not None:
            cast_marker_read(c, node_id, index, reads[index], memory)


# ── Globals a compositor of each family advertises ──────────────────────────

CORE_GLOBALS = [
    ("wl_compositor", 6), ("wl_subcompositor", 1), ("wl_shm", 2), ("wl_data_device_manager", 3),
    ("wl_seat", 9), ("wl_output", 4), ("xdg_wm_base", 6), ("zwp_linux_dmabuf_v1", 4),
    ("wp_viewporter", 1), ("wp_presentation", 2), ("zxdg_output_manager_v1", 3),
    ("wp_fractional_scale_manager_v1", 1), ("zwp_relative_pointer_manager_v1", 1),
    ("zwp_pointer_constraints_v1", 1), ("zwp_primary_selection_device_manager_v1", 1),
    ("xdg_activation_v1", 1), ("wp_single_pixel_buffer_manager_v1", 1),
    ("zwp_idle_inhibit_manager_v1", 1), ("wp_cursor_shape_manager_v1", 1),
]

WLROOTS_GLOBALS = CORE_GLOBALS + [
    ("zwlr_layer_shell_v1", 4), ("zwlr_output_manager_v1", 4), ("zwlr_screencopy_manager_v1", 3),
    ("zwlr_export_dmabuf_manager_v1", 1), ("zwlr_data_control_manager_v1", 2),
    ("ext_data_control_manager_v1", 1), ("zwp_virtual_keyboard_manager_v1", 1),
    ("zwlr_virtual_pointer_manager_v1", 2), ("zwlr_foreign_toplevel_manager_v1", 3),
    ("ext_foreign_toplevel_list_v1", 1), ("ext_idle_notifier_v1", 2),
    ("ext_session_lock_manager_v1", 1), ("ext_transient_seat_manager_v1", 1),
    ("wp_security_context_manager_v1", 1),
]

EXT_CAPTURE_GLOBALS = [
    ("ext_image_copy_capture_manager_v1", 1),
    ("ext_output_image_capture_source_manager_v1", 1),
    ("ext_foreign_toplevel_image_capture_source_manager_v1", 1),
]

GNOME_GLOBALS = CORE_GLOBALS + [
    ("gtk_shell1", 6), ("zwp_text_input_manager_v3", 1), ("ext_idle_notifier_v1", 2),
    ("wp_commit_timing_manager_v1", 1), ("wp_fifo_manager_v1", 1), ("xdg_toplevel_drag_manager_v1", 1),
    ("zwp_keyboard_shortcuts_inhibit_manager_v1", 1), ("wp_drm_lease_device_v1", 1),
]

KDE_GLOBALS = CORE_GLOBALS + [
    ("org_kde_kwin_server_decoration_manager", 1), ("zxdg_decoration_manager_v1", 1),
    ("org_kde_plasma_shell", 8), ("zwp_text_input_manager_v3", 1), ("ext_idle_notifier_v1", 2),
    ("wp_security_context_manager_v1", 1), ("zwp_keyboard_shortcuts_inhibit_manager_v1", 1),
    ("wp_color_manager_v1", 1), ("xdg_toplevel_drag_manager_v1", 1), ("wp_alpha_modifier_v1", 1),
    # Listed last, after the globals the earlier fixtures had: KWin hands the
    # selection to a client without focus through the wlroots protocol, and
    # changes outputs through its own.
    ("zwlr_data_control_manager_v1", 2), ("kde_output_management_v2", 12),
]

SCREEN_CAST_PROPERTIES = [
    ("AvailableCursorModes", u32(7)), ("AvailableSourceTypes", u32(7)), ("version", u32(5)),
]
REMOTE_DESKTOP_PROPERTIES = [("AvailableDeviceTypes", u32(7)), ("version", u32(2))]
INPUT_CAPTURE_PROPERTIES = [("SupportedCapabilities", u32(15)), ("version", u32(1))]

COMMON_PORTALS = [("Settings", 2), ("FileChooser", 4), ("Notification", 2), ("OpenURI", 5),
                  ("Inhibit", 3), ("Screenshot", 2), ("Print", 3), ("Account", 1)]

# The Clipboard interface, which GNOME and KDE export and the wlr backend does
# not. It is listed last, after the interfaces the earlier fixtures had.
CLIPBOARD_PORTAL = [("Clipboard", 1)]

GTK_DESCRIPTOR = ("/usr/share/xdg-desktop-portal/portals/gtk.portal", "desktop.gtk",
                  ["FileChooser", "Notification", "Inhibit", "Settings", "Print"], ["gnome"])


def environment(display, uid, present):
    return {"wayland_display": display, "xdg_runtime_dir": f"/run/user/{uid}", "present": present}


EVERYTHING = ["wayland_socket", "session_bus", "system_bus", "pw_dump", "pw_profiler"]
NO_DISPLAY = ["session_bus", "system_bus", "pw_dump", "pw_profiler"]


# ── The fixtures ────────────────────────────────────────────────────────────

def wlroots_sway():
    """Sway: the capture protocol, the wlr portal backend with no RemoteDesktop,
    and the virtual input protocols. A full build, so frames were captured."""
    c = Capture("example-sway", "6d1f0a9c3e5b47d2a8c4e7f1b2d3a495",
                "0c7a1e52-93b4-4d6f-8a21-5e9b7c3d1f04", 4_210_000_000_000,
                "2026-11-20T09:14:02.118340551+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    identity(c, "sway:wlroots", "wayland", "wayland-1", (1412, "sway", "/usr/bin/sway"), [
        ("Sway", "swaymsg -t get_version", "running compositor", "sway version 1.11\n", None),
        ("Sway", "sway --version", "installed program", "sway version 1.11\n", None),
    ])
    libei_install(c, {}, {"libei": "1.4.1"})
    logind(c, [
        ("2", 1000, "tester", "seat0", "_32", True, "active", False, "wayland", "user"),
        ("1", 1000, "tester", "", "_31", True, "active", False, "unspecified", "manager"),
    ])
    registry(c, WLROOTS_GLOBALS + EXT_CAPTURE_GLOBALS)
    portal(c, ":1.31",
           [("ScreenCast", 4)] + COMMON_PORTALS,
           {"ScreenCast": [("AvailableCursorModes", u32(3)), ("AvailableSourceTypes", u32(1)),
                           ("version", u32(4))]},
           [("desktop.wlr", ":1.33"), ("desktop.gtk", ":1.35")],
           [("/usr/share/xdg-desktop-portal/portals/wlr.portal", "desktop.wlr",
             ["Screenshot", "ScreenCast"], ["wlroots", "sway", "Wayfire", "river", "labwc"]),
            GTK_DESCRIPTOR])
    pipewire_graph(c, "1.4.2", "tester", "example-sway", [
        node(48, "alsa_output.pci-0000_00_1f.3.analog-stereo", "Audio/Sink", "running"),
        node(71, "example-player", "Stream/Output/Audio", "running",
             {"application.name": "Example Player"}),
    ])
    profiler(c, 6)
    # A presentation time on the monotonic clock comes before the arrival of
    # the record that carries it, which is in second 4212 of this boot.
    ext_image_copy(c, 6, "DP-1", 2560, 1440, 3, 4211)
    wlr_screencopy(c, 6, "DP-1", 2560, 1440, 3, 4212)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.write("wlroots-sway.json", 31_400_000)


# ── A pair for `dsitell compare` ────────────────────────────────────────────

def swaymsg_version(version):
    """What `swaymsg -t get_version` prints when its output is not a terminal:
    A JSON document, as sway 1.9 gave it."""
    major, minor = (int(part) for part in version.split("."))
    return json.dumps({
        "human_readable": version,
        "variant": "sway",
        "major": major,
        "minor": minor,
        "patch": 0,
        "loaded_config_file_name": "/home/example/.config/sway/config",
    }, indent=2) + "\n"


def pair_sway(name, version, boot, start_ns, timestamp, globals_, cast_version, source_types,
              frame_wait_ns, with_profiler, cpu_ns, running_answers=True):
    """One half of the comparison pair: The Sway desktop of `wlroots_sway`, with
    eight frames, so that a median rests on enough values to be compared."""
    c = Capture("example-sway", SWAY_MACHINE, boot, start_ns, timestamp)
    c.environment = environment("wayland-1", 1000,
                                EVERYTHING if with_profiler else EVERYTHING[:-1])
    identity(c, "sway:wlroots", "wayland", "wayland-1", (1412, "sway", "/usr/bin/sway"), [
        ("Sway", "swaymsg -t get_version", "running compositor",
         swaymsg_version(version) if running_answers else None,
         "the program exited with status 1 and printed nothing"),
        ("Sway", "sway --version", "installed program", f"sway version {version}\n", None),
    ])
    libei_install(c, {}, {"libei": "1.4.1"})
    logind(c, [
        ("2", 1000, "tester", "seat0", "_32", True, "active", False, "wayland", "user"),
    ])
    registry(c, globals_)
    portal(c, ":1.31",
           [("ScreenCast", cast_version)] + COMMON_PORTALS,
           {"ScreenCast": [("AvailableCursorModes", u32(3)),
                           ("AvailableSourceTypes", u32(source_types)),
                           ("version", u32(cast_version))]},
           [("desktop.wlr", ":1.33"), ("desktop.gtk", ":1.35")],
           [("/usr/share/xdg-desktop-portal/portals/wlr.portal", "desktop.wlr",
             ["Screenshot", "ScreenCast"], ["wlroots", "sway", "Wayfire", "river", "labwc"]),
            GTK_DESCRIPTOR])
    pipewire_graph(c, "1.4.2", "tester", "example-sway", [
        node(48, "alsa_output.pci-0000_00_1f.3.analog-stereo", "Audio/Sink", "running"),
    ])
    if with_profiler:
        profiler(c, 6)
    else:
        c.not_run("pipewire-profiler", "not_available",
                  "it needs the pw-profiler program, and this session has none")
    # Before the arrival of each record, as a time on the monotonic clock is.
    ext_image_copy(c, 6, "DP-1", 2560, 1440, 8, start_ns // 1_000_000_000 - 1,
                   wait_ns=frame_wait_ns)
    wlr_screencopy(c, 6, "DP-1", 2560, 1440, 3, start_ns // 1_000_000_000 + 2)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.write(name, cpu_ns)


def pair_sway_before():
    """The baseline: Sway 1.11, in the boot of `wlroots_sway`."""
    pair_sway("pair-sway-before.json", "1.11", SWAY_BOOT, 4_300_000_000_000,
              "2026-11-20T09:15:32.404118230+00:00", WLROOTS_GLOBALS + EXT_CAPTURE_GLOBALS,
              cast_version=4, source_types=1, frame_wait_ns=15_900_000, with_profiler=True,
              cpu_ns=30_800_000)


def pair_sway_after():
    """The candidate: The same machine after an upgrade and a reboot. Sway 1.12
    advertises neither virtual input manager, an older layer shell and a color
    manager; the portal's ScreenCast went up a version and offers windows; a
    frame takes half as long again; pw-profiler is no longer installed; and the
    running compositor did not answer the version command."""
    gone = ("zwlr_virtual_pointer_manager_v1", "zwp_virtual_keyboard_manager_v1")
    changed = [
        (interface, 3 if interface == "zwlr_layer_shell_v1" else version)
        for interface, version in WLROOTS_GLOBALS + EXT_CAPTURE_GLOBALS
        if interface not in gone
    ] + [("wp_color_manager_v1", 1)]
    pair_sway("pair-sway-after.json", "1.12", "7e41c0d9-2b6a-4f83-b5d7-91a3e8c64f20",
              212_000_000_000, "2026-11-24T16:02:47.930221604+00:00", changed,
              cast_version=5, source_types=3, frame_wait_ns=24_300_000, with_profiler=False,
              cpu_ns=33_100_000, running_answers=False)


def gnome():
    """GNOME: no capture protocol, the portal with RemoteDesktop version 2 and
    ScreenCast, PipeWire running. Taken with --allow-dialogs, so the libei
    connection was opened and two devices were resumed. Taken by a build from
    before the portal-screencast dissector, so it lists none: A reader has to
    cope with a capture that does not know the dissector."""
    c = Capture("example-gnome", "b84e2c7f19a04d63957fe01c3a6d8b22",
                "7f3d9b10-2a6c-4e85-b1d7-64c0a9e2f358", 12_870_000_000_000,
                "2026-11-21T14:40:51.905127334+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    identity(c, "GNOME", "wayland", "wayland-0",
             (2231, "gnome-shell", "/usr/bin/gnome-shell"),
             [("Mutter", "gnome-shell --version", "installed program", "GNOME Shell 48.1\n", None)])
    libei_install(c, {}, {"libei": "1.4.1", "libeis": "1.4.1"})
    logind(c, [
        ("3", 1000, "tester", "seat0", "_33", True, "active", False, "wayland", "user"),
        ("c1", 120, "gdm", "seat0", "c1", False, "closing", False, "wayland", "greeter"),
        ("1", 1000, "tester", "", "_31", True, "active", False, "unspecified", "manager"),
    ])
    registry(c, GNOME_GLOBALS)
    portal(c, ":1.52",
           [("RemoteDesktop", 2), ("ScreenCast", 5), ("InputCapture", 1), ("GlobalShortcuts", 1)]
           + COMMON_PORTALS + CLIPBOARD_PORTAL,
           {"RemoteDesktop": REMOTE_DESKTOP_PROPERTIES, "ScreenCast": SCREEN_CAST_PROPERTIES,
            "InputCapture": INPUT_CAPTURE_PROPERTIES},
           [("desktop.gnome", ":1.58"), ("desktop.gtk", ":1.61")],
           [("/usr/share/xdg-desktop-portal/portals/gnome.portal", "desktop.gnome",
             ["RemoteDesktop", "ScreenCast", "InputCapture", "Screenshot", "Settings"], ["gnome"]),
            GTK_DESCRIPTOR])
    pipewire_graph(c, "1.4.2", "tester", "example-gnome", [
        node(52, "alsa_output.pci-0000_00_1f.3.analog-stereo", "Audio/Sink", "suspended"),
    ])
    profiler(c, 0)
    c.begin("ext-image-copy")
    c.end("not_available",
          "the compositor does not offer ext_image_copy_capture_manager_v1", advance=700_000)
    c.begin("wlr-screencopy")
    c.end("not_available", NO_SCREENCOPY, advance=640_000)
    eis(c, [("connect_portal", False, 2_900_000), ("create_session", False, 4_100_000),
            ("select_devices", False, 3_300_000), ("start", True, 3_260_000_000),
            ("connect_to_eis", False, 1_700_000), ("handshake", False, 2_400_000)],
        [(0, "virtual pointer", "Virtual", ("pointer", "pointer_absolute", "button", "scroll")),
         (1, "virtual keyboard", "Virtual", ("keyboard",))],
        [4, 5])
    c.write("gnome.json", 44_900_000)


def eis_probe_ready():
    """What `dsisee eis probe --out` writes on a session whose compositor
    announces its libei devices at version 3 of `ei_device`: Each device is
    told `ready` by the instrument, and is resumed after it."""
    c = Capture("example-ready", "5c0e7a3914d84b6fa2b19d6e08f3c471",
                "c2a9e6d4-7b31-4f08-9e5a-3d1b8c60f247", 9_310_000_000_000,
                "2026-12-03T11:02:17.640218553+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    eis(c, [("connect_portal", False, 3_000_000), ("create_session", False, 4_300_000),
            ("select_devices", False, 3_100_000), ("start", True, 2_870_000_000),
            ("connect_to_eis", False, 1_800_000), ("handshake", False, 2_600_000)],
        [(0, "virtual pointer", "Virtual", ("pointer", "pointer_absolute", "button", "scroll")),
         (1, "virtual keyboard", "Virtual", ("keyboard",))],
        [4, 5], ei_device_version=3)
    c.write("eis-probe-ready.json", 12_400_000)


def kde():
    """KDE Plasma: no capture protocol, the portal with RemoteDesktop version 2
    and ScreenCast, PipeWire running, and the session locked. A default run:
    the libei dissector was skipped."""
    c = Capture("example-plasma", "42c9d07ae6f14b8395d1c3f7a0b62e58",
                "e15a8c64-7b02-49d3-a6f9-1d3c5b7e9024", 7_640_000_000_000,
                "2026-11-22T19:03:27.440871902+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    identity(c, "KDE", "wayland", "wayland-0",
             (1877, "kwin_wayland", "/usr/bin/kwin_wayland"),
             [("KWin", "kwin_wayland --version", "installed program", "kwin 6.3.4\n", None)])
    libei_install(c, {"libei": "1.4.1", "libeis": "1.4.1"}, {"libei": "1.4.1", "libeis": "1.4.1"})
    logind(c, [
        ("2", 1000, "tester", "seat0", "_32", True, "active", True, "wayland", "user"),
        ("1", 1000, "tester", "", "_31", True, "active", False, "unspecified", "manager"),
    ])
    registry(c, KDE_GLOBALS)
    portal(c, ":1.44",
           [("RemoteDesktop", 2), ("ScreenCast", 5), ("InputCapture", 1), ("GlobalShortcuts", 1)]
           + COMMON_PORTALS + CLIPBOARD_PORTAL,
           {"RemoteDesktop": REMOTE_DESKTOP_PROPERTIES, "ScreenCast": SCREEN_CAST_PROPERTIES,
            "InputCapture": INPUT_CAPTURE_PROPERTIES},
           [("desktop.kde", ":1.47")],
           [("/usr/share/xdg-desktop-portal/portals/kde.portal", "desktop.kde",
             ["RemoteDesktop", "ScreenCast", "InputCapture", "Screenshot", "Settings"], ["KDE"]),
            GTK_DESCRIPTOR])
    pipewire_graph(c, "1.4.5", "tester", "example-plasma", [
        node(49, "alsa_output.usb-Example_Audio-00.analog-stereo", "Audio/Sink", "running"),
        node(77, "example-browser", "Stream/Output/Audio", "running",
             {"application.name": "Example Browser"}),
    ])
    profiler(c, 5, driver=(49, "alsa_output.usb-Example_Audio-00.analog-stereo"),
             follower=(77, "example-browser"), base=7_655_000_000_000)
    c.begin("ext-image-copy")
    c.end("not_available",
          "the compositor does not offer ext_image_copy_capture_manager_v1", advance=650_000)
    c.begin("wlr-screencopy")
    c.end("not_available", NO_SCREENCOPY, advance=610000)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.write("kde.json", 36_200_000)


# ── Clipboard, outputs and audio ────────────────────────────────────────────

# The SHA-256 of the marker the clipboard driver fixture offers, which is the
# content the watcher fixture read. Neither capture holds the content.
MARKER_BYTES = 33
MARKER_SHA256 = "5c1b9f0c3a7e4d86b2f1a09c7d3e5b48a6c0f2e19d7b3a5c8e4f6012b9d7a3c1"

MUTTER_SERVICE = ("mutter-display-config", "org.gnome.Mutter.DisplayConfig",
                  "org.gnome.Mutter.DisplayConfig", "GetCurrentState", "GNOME")
KSCREEN_SERVICE = ("kscreen", "org.kde.KScreen", "org.kde.kscreen.Backend", "getConfig", "KDE")


def display_service(c, service, owner=None, activatable=None):
    """The `service` record of a display configuration dissector: Who owns the
    name, and when nobody does, whether the bus can start it."""
    _, bus_name, interface, method, _ = service
    pairs = [("bus_name", s(bus_name)), ("has_owner", b(owner is not None)),
             ("owner", s(owner) if owner is not None else "null")]
    if owner is None:
        pairs.append(("activatable", b(activatable)))
    c.record("service", m(*pairs, ("interface", s(interface)), ("method", s(method))))


def display_service_unowned(c, service, activatable):
    """A display configuration service nobody owns, as the dissector leaves
    it: The one record, and an outcome that says what the bus said."""
    mechanism, bus_name, _, _, desktop = service
    c.begin(mechanism)
    display_service(c, service, None, activatable)
    if activatable:
        detail = (f"the bus name {bus_name} has no owner, and D-Bus lists it as a name it can "
                  f"start a program for: The display configuration service of {desktop} is "
                  "normally started on demand, and nothing had started it. This command starts "
                  "nothing unless it is given --wake-services")
    else:
        detail = (f"the bus name {bus_name} has no owner, and D-Bus does not list it among the "
                  f"names it can start a program for: The display configuration service of "
                  f"{desktop} is not there to be started in this session")
    c.end("not_available", detail, advance=600_000)


NO_EXT_DATA_CONTROL = "the compositor does not advertise ext_data_control_manager_v1"
NO_WLR_DATA_CONTROL = "the compositor does not advertise zwlr_data_control_manager_v1"
NO_WLR_OUTPUT = "the compositor does not advertise zwlr_output_manager_v1"

TRANSFORM_NORMAL = m(("raw", u32(0)), ("name", s("normal")))


def f64(n):
    return {"f64": n}


def data_control(c, mechanism, manager, version, seat_global, selection, read=None):
    """A data-control watcher. `selection`: (offer number, mime types). `read`:
    (mime type, bytes, sha256, ns to the first byte, ns to the end) or nothing."""
    requested = None
    c.begin(mechanism)
    c.record("global_bound", m(("interface", s(manager)), ("version", u32(version))))
    c.record("get_data_device", m(("seat_global", u32(seat_global))), kind=OP,
             stamps=[c.stamp("requested")])
    c.record("seat_name", m(("seat_global", u32(seat_global)), ("name", s("seat0"))),
             kind="event")
    offer, mime_types = selection
    c.record("data_offer", m(("offer", u64(offer))), kind="event", advance=900_000,
             resource={"kind": "offer", "id": offer, "phase": "created"})
    for mime_type in mime_types:
        c.record("offer", m(("offer", u64(offer)), ("mime_type", s(mime_type))), kind="event",
                 advance=4_000, correlation={"id": offer})
    c.record("selection", m(("seat_global", u32(seat_global)), ("offer", u64(offer))),
             kind="event", advance=6_000, correlation={"id": offer})
    c.record("primary_selection", m(("seat_global", u32(seat_global)), ("offer", {"null": None})),
             kind="event", advance=3_000)
    if read is not None:
        mime_type, size, digest, to_first, to_end = read
        c.tick(40_000)
        requested = c.now
        fields = [("read", u64(0)), ("offer", u64(offer)), ("selection", s("selection")),
                  ("mime_type", s(mime_type))]
        c.record("receive", m(*fields), kind=OP, advance=0, stamps=[c.stamp("requested")],
                 correlation={"positional": 0})
        c.tick(to_end)
        c.record("received", m(*fields, ("bytes", u64(size)), ("sha256", s(digest)),
                               ("complete", b(True)), ("ended", s("end_of_data"))),
                 kind="event", advance=0, correlation={"positional": 0},
                 stamps=[c.stamp("requested", requested),
                         c.stamp("first_byte", requested + to_first), c.stamp("ended")])
    c.end()
    return requested


def wayland_outputs(c, outputs):
    """wl_output and xdg-output. `outputs`: (global, name, width, height,
    refresh in mHz, integer scale, logical size)."""
    c.begin("wayland-outputs")
    c.record("global_bound", m(("interface", s("zxdg_output_manager_v1")), ("version", u32(3))))
    for global_, name, width, height, refresh, scale, logical in outputs:
        resource = {"kind": "output", "id": global_, "phase": "updated"}
        c.record("global_bound", m(("interface", s("wl_output")), ("version", u32(4)),
                                   ("global", u32(global_))))
        event = lambda member, payload: c.record(member, payload, kind="event", advance=3_000,
                                                 resource=resource)
        event("wl_output.geometry", m(
            ("x", i32(0)), ("y", i32(0)), ("physical_width", i32(600)),
            ("physical_height", i32(340)), ("subpixel", m(("raw", u32(0)), ("name", s("unknown")))),
            ("make", s("Example Displays")), ("model", s("Panel 27")),
            ("transform", TRANSFORM_NORMAL)))
        event("wl_output.mode", m(("flags", bitmask(3, [(1, "current"), (2, "preferred")])),
                                  ("width", i32(width)), ("height", i32(height)),
                                  ("refresh", i32(refresh))))
        event("wl_output.scale", m(("factor", i32(scale))))
        event("wl_output.name", m(("name", s(name))))
        event("wl_output.description", m(("description", s(f"Example Displays Panel 27 ({name})"))))
        event("wl_output.done", m())
        event("xdg_output.logical_position", m(("x", i32(0)), ("y", i32(0))))
        event("xdg_output.logical_size", m(("width", i32(logical[0])), ("height", i32(logical[1]))))
        event("xdg_output.done", m())
    c.end()


def wlr_heads(c, head, name, modes, current, scale, serial):
    """The heads of wlr-output-management, for the watcher or, with the
    driver's mechanism begun, for the driver. `modes`: (mode number, width,
    height, refresh in mHz)."""
    event = lambda member, *pairs: c.record(member, m(*pairs), kind="event", advance=3_000)
    c.record("global_bound", m(("interface", s("zwlr_output_manager_v1")), ("version", u32(4))))
    event("head", ("head", u64(head)))
    event("head.name", ("head", u64(head)), ("name", s(name)))
    event("head.description", ("head", u64(head)),
          ("description", s(f"Example Displays Panel 27 ({name})")))
    for mode, width, height, refresh in modes:
        event("head.mode", ("head", u64(head)), ("mode", u64(mode)))
        event("mode.size", ("mode", u64(mode)), ("head", u64(head)), ("width", i32(width)),
              ("height", i32(height)))
        event("mode.refresh", ("mode", u64(mode)), ("head", u64(head)), ("refresh", i32(refresh)))
    event("head.enabled", ("head", u64(head)), ("enabled", i32(1)))
    event("head.current_mode", ("head", u64(head)), ("mode", u64(current)))
    event("head.position", ("head", u64(head)), ("x", i32(0)), ("y", i32(0)))
    event("head.transform", ("head", u64(head)), ("transform", TRANSFORM_NORMAL))
    event("head.scale", ("head", u64(head)), ("scale", f64(scale)))
    c.record("done", m(("serial", u32(serial))), kind="event", advance=3_000,
             correlation={"id": serial})


SWAY_MODES = [(4278190083, 2560, 1440, 59951), (4278190084, 1920, 1080, 60000)]


def not_available(c, mechanism, detail, advance=600_000):
    c.begin(mechanism)
    c.end("not_available", detail, advance=advance)


def audio_graph(c, version, user, host, sink_state, with_source):
    """A graph with a sink, a player linked to it, and the default metadata."""
    sink = node(48, "alsa_output.pci-0000_00_1f.3.analog-stereo", "Audio/Sink", sink_state)
    sink["info"]["params"] = {"Format": [{"mediaType": "audio", "mediaSubtype": "raw",
                                           "format": "S32LE", "rate": 48000, "channels": 2}]}
    objects = [sink, node(71, "example-player", "Stream/Output/Audio", "running",
                          {"application.name": "Example Player"})]
    defaults = [{"subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON",
                 "value": {"name": "alsa_output.pci-0000_00_1f.3.analog-stereo"}}]
    if with_source:
        objects.append(node(49, "alsa_input.pci-0000_00_1f.3.analog-stereo", "Audio/Source",
                            "suspended"))
        defaults.append({"subject": 0, "key": "default.audio.source", "type": "Spa:String:JSON",
                         "value": {"name": "alsa_input.pci-0000_00_1f.3.analog-stereo"}})
    objects.append({"id": 90, "type": "PipeWire:Interface:Link", "version": 3,
                    "permissions": ["r", "w", "x", "m"],
                    "info": {"output-node-id": 71, "output-port-id": 73, "input-node-id": 48,
                             "input-port-id": 52, "state": "active", "props": {"object.id": 90}}})
    objects.append({"id": 30, "type": "PipeWire:Interface:Metadata", "version": 3,
                    "permissions": ["r", "w", "x", "m"],
                    "props": {"metadata.name": "default", "object.id": 30},
                    "metadata": defaults})
    pipewire_graph(c, version, user, host, objects)


SWAY_MACHINE = "6d1f0a9c3e5b47d2a8c4e7f1b2d3a495"
SWAY_BOOT = "0c7a1e52-93b4-4d6f-8a21-5e9b7c3d1f04"


def sway_clipboard_outputs():
    """Sway, as `observe` sees its clipboard, outputs and audio: Both
    data-control protocols with a selection, read through the first, one
    output through wl_output and through wlr-output-management at a scale of
    1.5, and a sink the graph is running. It was taken while the clipboard
    driver fixture held its selection, on the same machine and boot, and the
    content it read has the driver's fingerprint."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 5_000_050_000_000,
                "2026-11-27T10:02:11.204118733+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    identity(c, "sway:wlroots", "wayland", "wayland-1", (1412, "sway", "/usr/bin/sway"), [
        ("Sway", "swaymsg -t get_version", "running compositor", "sway version 1.11\n", None),
    ])
    registry(c, WLROOTS_GLOBALS + EXT_CAPTURE_GLOBALS)
    portal(c, ":1.31", [("ScreenCast", 4)] + COMMON_PORTALS,
           {"ScreenCast": [("AvailableCursorModes", u32(3)), ("AvailableSourceTypes", u32(1)),
                           ("version", u32(4))]},
           [("desktop.wlr", ":1.33")],
           [("/usr/share/xdg-desktop-portal/portals/wlr.portal", "desktop.wlr",
             ["Screenshot", "ScreenCast"], ["wlroots", "sway"])])
    audio_graph(c, "1.4.2", "tester", "example-sway", "running", True)
    profiler(c, 6)
    text_types = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"]
    asked = data_control(
        c, "ext-data-control", "ext_data_control_manager_v1", 1, 13, (4278190080, text_types),
        read=("text/plain;charset=utf-8", MARKER_BYTES, MARKER_SHA256, 610_000, 640_000))
    data_control(c, "wlr-data-control", "zwlr_data_control_manager_v1", 2, 13,
                 (4278190080, text_types))
    wayland_outputs(c, [(42, "DP-1", 2560, 1440, 59951, 2, (1707, 960))])
    c.begin("wlr-output-management")
    wlr_heads(c, 4278190081, "DP-1", SWAY_MODES, 4278190083, 1.5, 7)
    c.end()
    display_service_unowned(c, MUTTER_SERVICE, False)
    display_service_unowned(c, KSCREEN_SERVICE, False)
    c.write("sway-clipboard-outputs.json", 28_700_000)
    return asked


def sway_clipboard_set(watcher_asked):
    """What `dsido clipboard set` wrote on Sway: The marker made the selection
    through wlr-data-control, asked for once by the watcher of the fixture
    above, and held for ten seconds. `watcher_asked` is when that watcher
    sent its receive request, on the clock the two captures share."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 5_000_000_000_000,
                "2026-11-27T10:02:21.118340551+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("set-wlr-data-control")
    text_types = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"]
    c.record("global_bound", m(("interface", s("zwlr_data_control_manager_v1")),
                               ("version", u32(2))))
    c.record("get_data_device", m(("seat_global", u32(13))), kind=OP,
             stamps=[c.stamp("requested")])
    c.record("selection", m(("seat_global", u32(13)), ("offer", {"null": None})), kind="event",
             advance=800_000)
    c.record("action", m(
        ("action", s("set_selection")), ("selection", s("selection")),
        ("seat_global", u32(13)), ("mime_types", lst([s(t) for t in text_types])),
        ("bytes", u64(MARKER_BYTES)), ("sha256", s(MARKER_SHA256)), ("hold_ms", u64(10_000)),
        ("replaces_mime_types", {"null": None}),
    ), kind=OP, stamps=[c.stamp("requested")])
    c.tick(30_000)
    requested = c.now
    c.tick(45_000)
    c.record("set_selection", m(("seat_global", u32(13))), kind=OP, advance=0,
             stamps=[c.stamp("requested", requested), c.stamp("sent")])
    # The compositor passes the watcher's request on to the source.
    c.now = watcher_asked + 180_000
    arrived = c.now
    c.tick(140_000)
    c.record("send", m(("mime_type", s("text/plain;charset=utf-8")),
                       ("fd", {"opaque_res": {"kind": "consumable", "meta": []}}),
                       ("bytes_written", u64(MARKER_BYTES))),
             kind="event", advance=0,
             stamps=[c.stamp("observed", arrived), c.stamp("written")])
    c.records[-1]["instrument_arrival_ns"] = arrived
    c.now = 5_010_000_200_000
    c.record("selection_released", m(("how", s("hold_elapsed")), ("sends", u64(1))), kind=OP,
             stamps=[c.stamp("requested")])
    c.end()
    c.write("sway-clipboard-set.json", 6_100_000, tool="dsido")


# ── The audio loop: A stream on a sink's monitor, and one that plays ────────

AUDIO_SINK = (48, "alsa_output.pci-0000_00_1f.3.analog-stereo")
AUDIO_QUANTUM = 1024
AUDIO_RATE = 48000
MARKER_FRAMES = 4094
# The graph's cycles, on the clock both captures share: One every quantum.
AUDIO_CYCLE_0 = 5_100_000_000_000
AUDIO_CYCLE_NS = 21_333_333
# The cycle of the watcher's stream in which the driver's stream began.
PLAY_BEGAN_IN_CYCLE = 6

PULLED = {"op": {"initiative": "peer_pull"}}

AUDIO_DERIVATION = ("the arrival of the buffer that holds the marker's first frame, plus that "
                    "frame's offset in the buffer at the stream's rate: The buffer's first frame "
                    "is taken to be at the buffer's arrival")
AUDIO_UNCERTAINTY = ("one buffer period at worst: A buffer's frames belong to one cycle of the "
                     "graph, and where in that cycle the instrument was handed the buffer is not "
                     "known")


def audio_cycle(n):
    return AUDIO_CYCLE_0 + n * AUDIO_CYCLE_NS


def spa_audio_format(param, param_name, negotiated=False):
    """The one format both audio streams offer, as the POD parser records it,
    or as the stream is handed it back once it is chosen."""
    def value(v):
        return spa_choice(0, "None", [v]) if negotiated else v

    properties = [
        spa_prop(1, "mediaType", value(spa_id(1, "audio"))),
        spa_prop(2, "mediaSubtype", value(spa_id(1, "raw"))),
        spa_prop(0x10001, "format", value(spa_id(0x11b, "F32_LE"))),
        spa_prop(0x10003, "rate", value(i32(AUDIO_RATE))),
        spa_prop(0x10004, "channels", value(i32(1))),
        spa_prop(0x10005, "position", lst([spa_id(2, "MONO")])),
    ]
    return m(("object_type", enumerated(0x40003, "Format")),
             ("object_id", enumerated(param, param_name)),
             ("properties", lst(properties)))


def spa_sink_format():
    """What an ALSA sink enumerates: Its sample formats, a range of rates and
    its two channels."""
    return m(("object_type", enumerated(0x40003, "Format")),
             ("object_id", enumerated(3, "EnumFormat")),
             ("properties", lst([
                 spa_prop(1, "mediaType", spa_id(1, "audio")),
                 spa_prop(2, "mediaSubtype", spa_id(1, "raw")),
                 spa_prop(0x10001, "format", spa_choice(3, "Enum", [
                     spa_id(0x10b, "S32_LE"), spa_id(0x10b, "S32_LE"), spa_id(0x10f, "S24_LE"),
                     spa_id(0x103, "S16_LE")])),
                 spa_prop(0x10003, "rate", spa_choice(1, "Range", [
                     i32(48000), i32(44100), i32(192000)])),
                 spa_prop(0x10004, "channels", i32(2)),
                 spa_prop(0x10005, "position", lst([spa_id(3, "FL"), spa_id(4, "FR")])),
             ])))


def stream_time(now, ticks, delay, queued_buffers, avail_buffers):
    return m(("now", {"i64": now}),
             ("rate", m(("num", u32(1)), ("denom", u32(AUDIO_RATE)))),
             ("ticks", u64(ticks)),
             ("delay", {"i64": delay}),
             ("queued", u64(0)),
             ("buffered", u64(0)),
             ("queued_buffers", u32(queued_buffers)),
             ("avail_buffers", u32(avail_buffers)))


def audio_data(frames):
    return lst([m(
        ("type", enumerated(2, "MemFd")),
        ("flags", bitmask(3, DATA_FLAGS)),
        ("fd", {"i64": 23}),
        ("mapoffset", u32(0)),
        ("maxsize", u32(32768)),
        ("chunk", m(("offset", u32(0)), ("size", u32(frames * 4)), ("stride", i32(4)),
                    ("flags", bitmask(0, CHUNK_FLAGS)))),
    )])


def audio_stream_opening(c, direction, own_node, properties, streaming_at):
    """What either audio stream records before its first buffer: The
    connection, the sink's formats, the states, the link to the sink and the
    format it settled on. The stream is streaming at `streaming_at`."""
    stream = {"kind": "stream", "id": own_node, "phase": "updated"}
    sink_node, sink_name = AUDIO_SINK
    c.now = streaming_at - 46_000_000
    c.record("stream_connect", m(
        ("direction", s(direction)),
        ("target", m(("default_sink", b(True)))),
        ("properties", m(*[(key, s(value)) for key, value in properties])),
        ("accepted_formats", lst([spa_audio_format(3, "EnumFormat")])),
        ("graph_position", not_read(
            "the graph's position (its clock, its position in frames and its quantum) reaches a "
            "stream as a pointer to a shared area, and reading through it needs unsafe code, "
            "which this program is built without")),
        ("stream_now", not_read(
            "pw_stream_get_nsec, the stream's clock read at the moment of the call, has no "
            "binding in the PipeWire client library this is built on. The instrument's own "
            "clock is read at that moment")),
    ), kind=OP, advance=0, stamps=[c.stamp("requested")], resource=stream)
    c.record("state_changed", m(("old", s("unconnected")), ("new", s("connecting"))),
             kind="event", advance=180_000, resource=stream)
    c.record("node_param", m(("node_id", u32(sink_node)), ("id", enumerated(3, "EnumFormat")),
                             ("index", u32(0)), ("param", spa_sink_format())),
             kind="event", advance=2_300_000,
             resource={"kind": "node", "id": sink_node, "phase": "updated"})
    c.record("param_changed", m(("id", enumerated(4, "Format")),
                                ("param", spa_audio_format(4, "Format", negotiated=True))),
             kind="event", advance=9_400_000, resource=stream)
    if direction == "input":
        # The stream that listens asks for the header metadata.
        c.record("stream_update_params", m(("params", lst([m(
            ("object_type", enumerated(0x40005, "ParamMeta")),
            ("object_id", enumerated(6, "Meta")),
            ("properties", lst([spa_prop(1, "type", spa_id(1, "Header")),
                                spa_prop(2, "size", i32(32))])),
        )]))), kind=OP, advance=60_000, stamps=[c.stamp("requested", c.now + 60_000)],
                 resource=stream)
    c.record("state_changed", m(("old", s("connecting")), ("new", s("paused"))),
             kind="event", advance=1_100_000, resource=stream)
    output_node, input_node = (sink_node, own_node) if direction == "input" else (own_node, sink_node)
    c.record("link", m(
        ("link_id", u32(140 if direction == "input" else 143)),
        ("output_node", u32(output_node)), ("input_node", u32(input_node)),
        ("peer_node", u32(sink_node)), ("peer_name", s(sink_name)),
        ("peer_media_class", s("Audio/Sink")),
    ), kind="event", advance=7_800_000, resource=stream)
    c.now = streaming_at
    c.record("state_changed", m(("old", s("paused")), ("new", s("streaming"))), kind="event",
             advance=0, resource=stream)
    return stream


# The play stream's schedule: 100 ms of silence, three markers 200 ms apart,
# 100 ms of silence, in buffers of one quantum. A marker begins with the
# first buffer at or after the frame it is due at.
PLAY_MARKER_BUFFERS = [5, 15, 24]
PLAY_BUFFERS = 33


def played_cycle(marker):
    """The graph cycle in which the buffer that begins a marker was written."""
    return PLAY_BEGAN_IN_CYCLE + PLAY_MARKER_BUFFERS[marker]


def sway_audio_stream(heard=3, expected=3, buffers=47):
    """What `dsisee audio stream --duration 1 --expect 3` wrote on Sway while
    the driver of the fixture below played: The default sink's monitor, 47
    buffers of one quantum, and each of the three markers found in the buffer
    of the cycle after the one it was written in."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, audio_cycle(0) - 70_000_000,
                "2026-11-27T10:04:02.511204187+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("audio-monitor-stream")
    stream = audio_stream_opening(c, "input", 112, [
        ("media.type", "Audio"), ("media.category", "Capture"), ("media.role", "Music"),
        ("stream.capture.sink", "true")], audio_cycle(0) - 9_000_000)
    arrivals = []
    for index in range(buffers):
        # Each buffer reaches the instrument a little after its cycle begins.
        c.now = audio_cycle(index) + 400_000 + (index * 7919) % 60_000
        arrivals.append(c.now)
        time = stream_time(audio_cycle(index), 2_880_000 + index * AUDIO_QUANTUM, 1024, 0, 0)
        c.record("buffer", m(
            ("datas", audio_data(AUDIO_QUANTUM)), ("metas", m()),
            ("frames", u64(AUDIO_QUANTUM)), ("first_frame", u64(index * AUDIO_QUANTUM)),
            ("stream_time", time),
        ), kind="event", advance=0, batch_ref=index, resource=stream,
                 stamps=[c.stamp("observed"),
                         c.stamp("stream_time_now", audio_cycle(index), "kernel_monotonic")])
    ended = audio_cycle(buffers) + 2_100_000
    c.now = ended
    c.record("detector", m(
        ("marker", s("mls-11x2")), ("marker_frames", u64(MARKER_FRAMES)), ("rate", u32(AUDIO_RATE)),
        ("threshold", f64(0.25)),
        ("expected", {"null": None} if expected is None else u32(expected)),
        ("listening", b(True)),
    ), kind="derived", advance=0)
    for marker in range(heard):
        # What was written in one cycle is on the monitor in the next.
        index = played_cycle(marker) + 1
        c.now = arrivals[index]
        c.record("marker_detected", m(
            ("index", u32(marker)), ("marker", s("mls-11x2")),
            ("first_frame", u64(index * AUDIO_QUANTUM)),
            ("score", f64([0.99991, 0.99987, 0.99993][marker])),
            ("buffer", u64(index)), ("offset_in_buffer", u64(0)),
            ("buffer_frames", u64(AUDIO_QUANTUM)),
            ("derivation", s(AUDIO_DERIVATION)),
            ("uncertainty_ns", u64(AUDIO_CYCLE_NS)),
            ("uncertainty", s(AUDIO_UNCERTAINTY)),
            ("stream_time", stream_time(audio_cycle(index),
                                        2_880_000 + index * AUDIO_QUANTUM, 1024, 0, 0)),
        ), kind="derived", advance=0, batch_ref=index,
                 stamps=[c.stamp("observed"), c.stamp("marker_start"),
                         c.stamp("stream_time_now", audio_cycle(index), "kernel_monotonic")])
    c.now = ended
    c.end()
    c.write("sway-audio-stream.json", 96_400_000)


def sway_audio_play():
    """What `dsido audio play --repeat 3 --interval-ms 200 --lead-ms 100
    --tail-ms 100` wrote on Sway, on the machine and boot of the watcher
    above and while it listened: 33 buffers of one quantum, each written when
    the graph asked, and a marker begun with the buffers 5, 15 and 24."""
    began = audio_cycle(PLAY_BEGAN_IN_CYCLE)
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, began - 62_000_000,
                "2026-11-27T10:04:02.938771604+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("play-audio-marker")
    c.now = began - 61_000_000
    c.record("action", m(
        ("action", s("play_marker")), ("marker", s("mls-11x2")),
        ("marker_frames", u64(MARKER_FRAMES)), ("rate", u32(AUDIO_RATE)), ("channels", u32(1)),
        ("sample_format", m(("raw", u32(0x11b)), ("name", s("F32_LE")))),
        ("level_dbfs", f64(-40.0)), ("amplitude", f64(0.01)), ("repeat", u32(3)),
        ("interval_frames", u64(9600)), ("lead_frames", u64(4800)), ("tail_frames", u64(4800)),
    ), kind=OP, advance=0, stamps=[c.stamp("requested")])
    stream = audio_stream_opening(c, "output", 118, [
        ("media.type", "Audio"), ("media.category", "Playback"), ("media.role", "Music")],
        began - 4_000_000)
    for index in range(PLAY_BUFFERS):
        cycle = audio_cycle(PLAY_BEGAN_IN_CYCLE + index)
        requested = cycle + 900_000 + (index * 4099) % 30_000
        written = requested + 38_000
        first_frame = index * AUDIO_QUANTUM
        time = stream_time(cycle, 2_901_504 + first_frame, 2560, 1, 7)
        fields = [
            ("datas", audio_data(AUDIO_QUANTUM)), ("requested_frames", u64(AUDIO_QUANTUM)),
            ("frames", u64(AUDIO_QUANTUM)), ("first_frame", u64(first_frame)),
            ("stream_time", time),
        ]
        stamps = [c.stamp("requested", requested), c.stamp("written", written),
                  c.stamp("stream_time_now", cycle, "kernel_monotonic")]
        marker = None
        for number, begins in enumerate(PLAY_MARKER_BUFFERS):
            marker_frame = (index - begins) * AUDIO_QUANTUM
            if 0 <= marker_frame < MARKER_FRAMES:
                marker = number
                fields.append(("marker", m(
                    ("index", u32(number)), ("first_frame", u64(begins * AUDIO_QUANTUM)),
                    ("marker_frame", u64(marker_frame)), ("offset_in_buffer", u64(0)),
                    ("frames", u64(min(AUDIO_QUANTUM, MARKER_FRAMES - marker_frame))))))
        c.now = requested
        c.record("buffer_written", m(*fields), kind=PULLED, advance=0, batch_ref=index,
                 resource=stream, stamps=stamps)
        if marker is not None and index == PLAY_MARKER_BUFFERS[marker]:
            c.record("marker_played", m(
                ("index", u32(marker)), ("first_frame", u64(first_frame)), ("buffer", u64(index)),
                ("offset_in_buffer", u64(0)), ("stream_time", time),
            ), kind=PULLED, advance=0, batch_ref=index, stamps=stamps)
    c.now = audio_cycle(PLAY_BEGAN_IN_CYCLE + PLAY_BUFFERS) + 1_300_000
    c.end()
    c.write("sway-audio-play.json", 11_800_000, tool="dsido")


def sway_output_set():
    """What `dsido output set --scale 2` wrote on Sway: The change tested,
    applied, held and put back, with the head events each caused."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 5_100_000_000_000,
                "2026-11-27T10:04:02.551207318+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    head = 4278190081
    c.begin("set-wlr-output")
    wlr_heads(c, head, "DP-1", SWAY_MODES, 4278190083, 1.5, 7)
    mode = m(("mode", u64(4278190083)), ("width", i32(2560)), ("height", i32(1440)),
             ("refresh", i32(59951)))

    def state(member, scale, restored=None):
        pairs = [("head", u64(head)), ("name", s("DP-1")), ("enabled", b(True)), ("mode", mode),
                 ("scale", f64(scale)), ("transform", TRANSFORM_NORMAL),
                 ("position", m(("x", i32(0)), ("y", i32(0))))]
        if restored is not None:
            pairs.append(("restored", b(restored)))
        c.record(member, m(*pairs))

    def configure(number, member, purpose, serial, set_, answer_after, events=()):
        c.tick(20_000)
        requested = c.now
        c.tick(35_000)
        c.record(member, m(("configuration", u64(number)), ("purpose", s(purpose)),
                           ("serial", u32(serial)), ("head", u64(head)), ("set", set_)),
                 kind=OP, advance=0, correlation={"positional": number},
                 stamps=[c.stamp("requested", requested), c.stamp("sent")])
        for after, event_member, pairs, correlation in events:
            c.now = requested + after
            c.record(event_member, m(*pairs), kind="event", advance=0, correlation=correlation)
        c.now = requested + answer_after
        c.record("configuration.succeeded", m(("configuration", u64(number))), kind="event",
                 advance=0, correlation={"positional": number})

    c.record("action", m(
        ("action", s("set_output")), ("output", s("DP-1")), ("head", u64(head)),
        ("set", m(("scale", f64(2.0)))), ("test_only", b(False)), ("hold_ms", u64(5_000)),
    ), kind=OP, stamps=[c.stamp("requested")])
    state("state_before", 1.5)
    configure(0, "test", "test", 7, m(("scale", f64(2.0))), 1_900_000)
    configure(1, "apply", "apply", 7, m(("scale", f64(2.0))), 9_400_000, [
        (8_700_000, "head.scale", [("head", u64(head)), ("scale", f64(2.0))], None),
        (8_750_000, "done", [("serial", u32(8))], {"id": 8}),
    ])
    c.tick(5_000_000_000)
    before = m(("mode", mode), ("scale", f64(1.5)), ("transform", TRANSFORM_NORMAL),
               ("position", m(("x", i32(0)), ("y", i32(0)))))
    configure(2, "apply", "restore", 8, before, 8_800_000, [
        (8_100_000, "head.scale", [("head", u64(head)), ("scale", f64(1.5))], None),
        (8_150_000, "done", [("serial", u32(9))], {"id": 9}),
    ])
    state("state_after", 1.5, restored=True)
    c.end()
    c.write("sway-output-set.json", 7_400_000, tool="dsido")


def gnome_clipboard_outputs():
    """GNOME, taken with --allow-dialogs: No data-control protocol, the
    clipboard through the portal on a RemoteDesktop session that was started
    with the clipboard enabled, and the display configuration from Mutter."""
    c = Capture("example-gnome", "b84e2c7f19a04d63957fe01c3a6d8b22",
                "7f3d9b10-2a6c-4e85-b1d7-64c0a9e2f358", 13_100_000_000_000,
                "2026-11-27T11:20:40.905127334+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    identity(c, "GNOME", "wayland", "wayland-0",
             (2231, "gnome-shell", "/usr/bin/gnome-shell"),
             [("Mutter", "gnome-shell --version", "installed program", "GNOME Shell 48.7\n", None)])
    registry(c, GNOME_GLOBALS)
    portal(c, ":1.52",
           [("RemoteDesktop", 2), ("ScreenCast", 5), ("InputCapture", 1)] + COMMON_PORTALS
           + CLIPBOARD_PORTAL,
           {"RemoteDesktop": REMOTE_DESKTOP_PROPERTIES, "ScreenCast": SCREEN_CAST_PROPERTIES,
            "InputCapture": INPUT_CAPTURE_PROPERTIES},
           [("desktop.gnome", ":1.58")],
           [("/usr/share/xdg-desktop-portal/portals/gnome.portal", "desktop.gnome",
             ["RemoteDesktop", "ScreenCast", "InputCapture", "Clipboard", "Screenshot"],
             ["gnome"])])
    audio_graph(c, "1.4.2", "tester", "example-gnome", "suspended", False)
    profiler(c, 0)
    not_available(c, "ext-data-control", NO_EXT_DATA_CONTROL)
    not_available(c, "wlr-data-control", NO_WLR_DATA_CONTROL)
    wayland_outputs(c, [(38, "eDP-1", 2880, 1800, 90001, 2, (1440, 900))])
    not_available(c, "wlr-output-management", NO_WLR_OUTPUT)

    c.begin("mutter-display-config")
    display_service(c, MUTTER_SERVICE, ":1.24")
    requested = c.now
    c.tick(1_300_000)
    c.record("reply", m(("interface", s("org.gnome.Mutter.DisplayConfig")),
                        ("method", s("GetCurrentState")),
                        ("signature", s("ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv}")),
                        ("read", b(True))), advance=0)

    def mutter_mode(mode_id, width, height, refresh, current):
        props = [["is-current", b(True)], ["is-preferred", b(True)]] if current else []
        return lst([s(mode_id), i32(width), i32(height), f64(refresh), f64(2.0),
                    lst([f64(1.0), f64(1.25), f64(1.5), f64(2.0)]), {"map": props}])

    monitor = lst([
        lst([s("eDP-1"), s("EXD"), s("0x1234"), s("0x00000000")]),
        lst([mutter_mode("2880x1800@90.001", 2880, 1800, 90.001, True),
             mutter_mode("2880x1800@60.001", 2880, 1800, 60.001, False),
             mutter_mode("1920x1200@60.000", 1920, 1200, 60.0, False)]),
        m(("is-builtin", b(True)), ("display-name", s("Built-in display"))),
    ])
    logical = lst([i32(0), i32(0), f64(2.0), u32(0), b(True),
                   lst([lst([s("eDP-1"), s("EXD"), s("0x1234"), s("0x00000000")])]), m()])
    c.record("current_state", m(
        ("serial", u32(3)), ("monitors", lst([monitor])), ("logical_monitors", lst([logical])),
        ("properties", m(("layout-mode", u32(1)), ("supports-changing-layout-mode", b(True)),
                         ("global-scale-required", b(False)))),
    ), advance=0, stamps=[c.stamp("requested", requested), c.stamp("answered")])
    c.end()
    display_service_unowned(c, KSCREEN_SERVICE, False)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)

    c.begin("portal-clipboard")
    found_before(c)
    for name, awaits_person, length in [
            ("connect_portal", False, 2_700_000), ("connect_clipboard", False, 900_000),
            ("create_session", False, 3_900_000), ("request_clipboard", False, 1_100_000),
            ("select_devices", False, 3_000_000), ("start", True, 4_120_000_000)]:
        begun = c.now
        c.tick(length)
        c.record(f"portal_{name}", m(("phase", s(name)), ("awaits_person", b(awaits_person))),
                 kind=OP, advance=0,
                 stamps=[c.stamp("phase_start", begun), c.stamp("phase_end")])
        c.tick(8_000)
    c.record("clipboard_version", m(("version", u32(1)), ("remote_desktop_version", u32(2))))
    c.record("clipboard_enabled", m(("enabled", b(True))), advance=0)
    c.end()
    c.write("gnome-clipboard-outputs.json", 41_300_000)


def gnome_base(c, host):
    """What the three screen cast fixtures have under the cast: A GNOME session
    with the portal and PipeWire up, and no capture protocol."""
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    identity(c, "GNOME", "wayland", "wayland-0",
             (2231, "gnome-shell", "/usr/bin/gnome-shell"),
             [("Mutter", "gnome-shell --version", "installed program", "GNOME Shell 48.1\n", None)])
    libei_install(c, {}, {"libei": "1.4.1", "libeis": "1.4.1"})
    logind(c, [
        ("3", 1000, "tester", "seat0", "_33", True, "active", False, "wayland", "user"),
        ("1", 1000, "tester", "", "_31", True, "active", False, "unspecified", "manager"),
    ])
    registry(c, GNOME_GLOBALS)
    portal(c, ":1.52",
           [("RemoteDesktop", 2), ("ScreenCast", 5), ("InputCapture", 1)] + COMMON_PORTALS,
           {"RemoteDesktop": REMOTE_DESKTOP_PROPERTIES, "ScreenCast": SCREEN_CAST_PROPERTIES},
           [("desktop.gnome", ":1.58"), ("desktop.gtk", ":1.61")],
           [("/usr/share/xdg-desktop-portal/portals/gnome.portal", "desktop.gnome",
             ["RemoteDesktop", "ScreenCast", "InputCapture", "Screenshot", "Settings"], ["gnome"]),
            GTK_DESCRIPTOR])
    pipewire_graph(c, "1.4.2", "tester", host, [
        node(52, "alsa_output.pci-0000_00_1f.3.analog-stereo", "Audio/Sink", "suspended"),
    ])
    profiler(c, 0)
    c.begin("ext-image-copy")
    c.end("not_available",
          "the compositor does not offer ext_image_copy_capture_manager_v1", advance=700_000)
    c.begin("wlr-screencopy")
    c.end("not_available", NO_SCREENCOPY, advance=640_000)


CAST_PHASES = [("connect_portal", False, 3_100_000), ("create_session", False, 5_200_000),
               ("select_sources", False, 2_800_000), ("start", True, 4_180_000_000),
               ("open_pipewire_remote", False, 1_400_000)]


def gnome_screencast():
    """GNOME, with the screen cast read by a build that has a PipeWire client:
    A monitor through the portal, six DMA-BUF buffers at about 60 a second,
    each with damage. `observe --allow-dialogs`, with the libei dialog declined
    so that the cast is the one session in the capture."""
    c = Capture("example-gnome-3", "a17c4e9b02d84f6a8c35d1e7b9f20c46",
                "3e8b6d41-5c72-4a09-9f1e-b2d4c6a8e013", 23_410_000_000_000,
                "2026-11-26T10:22:18.204771690+00:00")
    gnome_base(c, "example-gnome-3")
    c.begin("portal-screencast")
    cast_session(c, CAST_PHASES, 5, 1, 2,
                 [monitor_stream(87, (0, 0), (2560, 1440), "b7e2", 4412)])
    size = (2560, 1440)
    modifiers = [0x0100000000000002, 0, MOD_INVALID]
    cast_stream(
        c, 87,
        accepted=[spa_video_format(3, 8, modifiers, size, (0, 1), [(60, 1), (1, 1), (240, 1)]),
                  spa_video_format(3, 8, None, size, (0, 1), [(60, 1), (1, 1), (240, 1)])],
        offered=[spa_video_format(3, 8, modifiers, size, (0, 1), [(60, 1), (1, 1), (60, 1)]),
                 spa_video_format(3, 12, modifiers, size, (0, 1), [(60, 1), (1, 1), (60, 1)]),
                 spa_video_format(3, 8, None, size, (0, 1), [(60, 1), (1, 1), (60, 1)])],
        chosen=spa_negotiated_format(8, 0x0100000000000002, size, (0, 1),
                                       [(60, 1), (1, 1), (60, 1)]),
        buffers=[
            (41_300_000 if index == 0 else since,
             23_415_900_000_000 + index * 16_666_667,
             spa_buffer(3, 14_745_600, 10_240, 2200 + index, 23_415_900_000_000 + index * 16_666_667,
                        damage=damage))
            for index, (since, damage) in enumerate([
                (0, [(0, 0, 2560, 1440)]),
                (16_702_000, [(412, 300, 640, 480)]),
                (16_655_000, [(412, 300, 640, 480), (0, 1408, 2560, 32)]),
                (16_671_000, [(412, 300, 640, 480)]),
                (16_640_000, [(980, 610, 24, 24)]),
                (16_690_000, [(412, 300, 640, 480)]),
            ])
        ],
        # Taken with `--modifiers` naming the three the stream was offered.
        asked=modifiers)
    c.tick(1_900_000_000)
    c.end()
    c.begin("eis")
    c.end("refused",
          "starting the RemoteDesktop session: the request was cancelled, which is what the "
          "portal reports when the permission dialog is declined or closed (after 2.3 s)",
          advance=2_310_000_000)
    c.write("gnome-screencast.json", 61_700_000)


def kde_screencast():
    """KDE Plasma, with the screen cast read: A monitor with the cursor as
    metadata, five memory buffers, and one wait between two of them long enough
    to be a gap."""
    c = Capture("example-plasma-2", "8d0f2b6a4c1e4793b5a7c9e1d3f50b28",
                "91c3e5a7-0b2d-4f68-8a1c-3e5d7f9b1a24", 9_120_000_000_000,
                "2026-11-26T11:47:03.515902476+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    identity(c, "KDE", "wayland", "wayland-0",
             (1877, "kwin_wayland", "/usr/bin/kwin_wayland"),
             [("KWin", "kwin_wayland --version", "installed program", "kwin 6.3.4\n", None)])
    libei_install(c, {}, {"libei": "1.4.1", "libeis": "1.4.1"})
    logind(c, [
        ("2", 1000, "tester", "seat0", "_32", True, "active", False, "wayland", "user"),
        ("1", 1000, "tester", "", "_31", True, "active", False, "unspecified", "manager"),
    ])
    registry(c, KDE_GLOBALS)
    portal(c, ":1.44",
           [("RemoteDesktop", 2), ("ScreenCast", 5), ("InputCapture", 1)] + COMMON_PORTALS,
           {"RemoteDesktop": REMOTE_DESKTOP_PROPERTIES, "ScreenCast": SCREEN_CAST_PROPERTIES},
           [("desktop.kde", ":1.47")],
           [("/usr/share/xdg-desktop-portal/portals/kde.portal", "desktop.kde",
             ["RemoteDesktop", "ScreenCast", "InputCapture", "Screenshot", "Settings"], ["KDE"])])
    pipewire_graph(c, "1.4.5", "tester", "example-plasma-2", [
        node(49, "alsa_output.usb-Example_Audio-00.analog-stereo", "Audio/Sink", "suspended"),
    ])
    profiler(c, 0)
    c.begin("ext-image-copy")
    c.end("not_available",
          "the compositor does not offer ext_image_copy_capture_manager_v1", advance=650_000)
    c.begin("wlr-screencopy")
    c.end("not_available", NO_SCREENCOPY, advance=610_000)
    c.begin("portal-screencast")
    cast_session(c, [("connect_portal", False, 2_700_000), ("create_session", False, 3_900_000),
                     ("select_sources", False, 2_200_000), ("start", True, 6_420_000_000),
                     ("open_pipewire_remote", False, 1_100_000)],
                 5, 1, 4, [monitor_stream(64, (0, 0), (1920, 1080), "DP-2", 2077)])
    size = (1920, 1080)
    cast_stream(
        c, 64,
        accepted=[spa_video_format(3, 8, None, size, (0, 1), [(60, 1), (1, 1), (240, 1)])],
        offered=[spa_video_format(3, 8, None, size, (0, 1), [(60, 1), (1, 1), (60, 1)]),
                 spa_video_format(3, 12, None, size, (0, 1), [(60, 1), (1, 1), (60, 1)])],
        chosen=spa_negotiated_format(8, None, size, (0, 1), [(60, 1), (1, 1), (60, 1)]),
        buffers=[
            (since, 9_126_000_000_000 + offset,
             spa_buffer(2, 8_294_400, 7_680, 100 + index, 9_126_000_000_000 + offset,
                        damage=[(0, 0, 1920, 1080)] if index == 0 else [(300, 200, 800, 600)],
                        cursor=(640 + index * 12, 512), fd=27, data_flags=9))
            for index, (since, offset) in enumerate([
                (58_400_000, 0),
                (16_690_000, 16_666_000),
                (16_650_000, 33_333_000),
                (216_700_000, 250_000_000),
                (16_660_000, 266_666_000),
            ])
        ])
    c.tick(1_600_000_000)
    c.end()
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.write("kde-screencast.json", 58_300_000)


def screencast_stream_unread():
    """GNOME, as a build without a PipeWire client records a screen cast: The
    portal session was opened and answered with a stream, and the stream was
    not read. `dsisee capture observe --route portal --out`, so one dissector."""
    c = Capture("example-gnome-4", "c5e7a9b1d3f24c68a0b2d4f6e8a1c3e5",
                "6a8c0e24-7b9d-4f13-a5c7-e9b1d3f5a7c9", 31_900_000_000_000,
                "2026-11-26T13:05:40.118264305+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    c.begin("portal-screencast")
    cast_session(c, CAST_PHASES, 5, 3, 2,
                 [monitor_stream(93, (1920, 0), (2560, 1440), "c41a", 5120)])
    c.record("pipewire_stream", m(("node_id", u32(93)), ("buffers", not_read(NO_CLIENT))),
             advance=20_000, resource={"kind": "stream", "id": 93, "phase": "updated"})
    c.end()
    c.write("screencast-stream-unread.json", 12_800_000)


def no_wayland():
    """An X11 session: no Wayland display, the portal with only the gtk backend."""
    c = Capture("example-x11", "9a3b5c7d1e2f40618293a4b5c6d7e8f9",
                "3b6e1d70-c4a8-4f29-9e05-8a2d7f1c4b63", 250_300_000_000_000,
                "2026-11-23T08:22:10.006642278+00:00")
    c.environment = environment(None, 1000, NO_DISPLAY)
    identity(c, "XFCE", "x11", None, None,
             "the compositor's process was not identified, and no version method is known for "
             "the desktop name `XFCE`")
    libei_install(c, {}, {"libei": "1.3.901", "libeis": "1.3.901"}, uinput=None)
    logind(c, [
        ("4", 1000, "tester", "seat0", "_34", True, "active", False, "x11", "user"),
        ("1", 1000, "tester", "", "_31", True, "active", False, "unspecified", "manager"),
    ])
    c.not_run("wayland-registry", "not_available", NO_WAYLAND)
    portal(c, ":1.30", COMMON_PORTALS, {},
           [("PermissionStore", ":1.28"), ("desktop.gtk", ":1.34")],
           [GTK_DESCRIPTOR])
    pipewire_graph(c, "1.4.2", "tester", "example-x11", [
        node(55, "alsa_output.pci-0000_00_1b.0.analog-stereo", "Audio/Sink", "suspended"),
    ])
    profiler(c, 0)
    c.not_run("ext-image-copy", "not_available", NO_WAYLAND)
    c.not_run("wlr-screencopy", "not_available", NO_WAYLAND)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.write("no-wayland.json", 22_500_000)


def portal_not_running():
    """labwc with no portal frontend on the bus and none the bus could start:
    A backend's descriptor is installed and the frontend is not. wlr-screencopy
    and the virtual input protocols are advertised, so capture and input still
    have a route. The labwc version command is not installed."""
    c = Capture("example-labwc", "d2e4f6a8b0c14e3597a1b3c5d7e9f012",
                "a94c2e6b-1f38-4d7a-b5c0-3e8f6a1d2c79", 1_930_000_000_000,
                "2026-11-24T11:47:39.271508116+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    identity(c, "labwc:wlroots", "wayland", "wayland-0", (1120, "labwc", "/usr/local/bin/labwc"), [
        ("labwc", "labwc --version", "installed program", None,
         "`labwc` is not installed or not on PATH"),
    ])
    libei_install(c, {}, {})
    logind(c, [
        ("1", 1000, "tester", "seat0", "_31", True, "active", False, "wayland", "user"),
    ])
    registry(c, WLROOTS_GLOBALS)
    portal(c, None, [], {}, [],
           [("/usr/share/xdg-desktop-portal/portals/wlr.portal", "desktop.wlr",
             ["Screenshot", "ScreenCast"], ["wlroots", "sway", "Wayfire", "river", "labwc"])],
           activatable=False)
    pipewire_graph(c, "1.2.7", "tester", "example-labwc", [
        node(40, "alsa_output.pci-0000_05_00.6.analog-stereo", "Audio/Sink", "suspended"),
    ])
    profiler(c, 0)
    c.begin("ext-image-copy")
    c.end("not_available",
          "the compositor does not offer ext_image_copy_capture_manager_v1", advance=690_000)
    wlr_screencopy(c, 6, "HDMI-A-1", 1920, 1080, 3, 912)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.write("portal-not-running.json", 27_800_000)


def dissector_failures():
    """GNOME on a session where the portal did not answer in time and pw-dump
    failed. What those two would have shown is not examined, and input has only
    the built-in table to go on."""
    c = Capture("example-gnome-2", "5e7a9c1b3d5f4a6082b4c6d8e0f2a4c6",
                "c2d81f47-6a39-4b05-8e7c-9f1a3b5d7e20", 88_120_000_000_000,
                "2026-11-25T16:09:44.630215873+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    identity(c, "GNOME", "wayland", "wayland-0",
             (3310, "gnome-shell", "/usr/bin/gnome-shell"),
             [("Mutter", "gnome-shell --version", "installed program", "GNOME Shell 47.4\n", None)])
    libei_install(c, {}, {"libei": "1.3.1", "libeis": "1.3.1"})
    logind(c, [
        ("5", 1000, "tester", "seat0", "_35", True, "active", False, "wayland", "user"),
        ("1", 1000, "tester", "", "_31", True, "active", False, "unspecified", "manager"),
    ])
    registry(c, GNOME_GLOBALS)
    c.begin("portal")
    c.end("timed_out",
          "asking the session bus who owns org.freedesktop.portal.Desktop: no reply within 25 "
          "seconds", advance=25_000_000_000)
    c.begin("pipewire-graph")
    c.end("failed", "`pw-dump` exited with status 1: can't connect: Host is down",
          advance=11_000_000)
    c.begin("pipewire-profiler")
    c.end("failed", "`pw-profiler` exited with status 1: can't connect: Host is down",
          advance=9_000_000)
    c.begin("ext-image-copy")
    c.end("not_available",
          "the compositor does not offer ext_image_copy_capture_manager_v1", advance=700_000)
    c.begin("wlr-screencopy")
    c.end("not_available", NO_SCREENCOPY, advance=640_000)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.write("dissector-failures.json", 24_100_000)


def redaction():
    """A capture holding each kind of value the bundle redacts, in the places
    the dissectors put them: two login names, two user identifiers, the
    user's groups, a host name, the machine identifier, a home directory, two
    session identifiers, two bus names, an output's identifier, a stream's
    title, and a MAC, an IPv4, an IPv6 and a mail address. One application is
    named after the host, which the bundle leaves alone and counts.

    It also holds the spellings a value is found in beside its own: The home
    directory with escaped slashes, as a program's JSON output has it, the
    login and the host in another case, the machine identifier as a UUID in
    upper case, the identifiers inside the names of systemd units, a bus
    name inside a sentence, and a private value as the key of a map. And it
    holds what only looks private and is kept: A version of four numbers."""
    user, uid, host = "mlindqvist", 1001, "saturn-desk"
    machine_id = "0f1e2d3c4b5a69788796a5b4c3d2e1f0"
    c = Capture(host, machine_id, "5b0c9a52-7d1e-4f6a-9c3b-2e8d4a6f1b70", 61_500_000_000_000,
                "2026-11-19T10:31:05.512004117+00:00")
    c.environment = environment("wayland-1", uid,
                                ["wayland_socket", "session_bus", "system_bus", "pw_dump"])
    as_json = json.dumps({
        "human_readable": "1.10.1", "variant": "sway", "major": 1, "minor": 10, "patch": 1,
        "loaded_config_file_name": f"/home/{user}/.config/sway/config",
    }).replace("/", "\\/") + "\n"
    identity(c, "sway", "wayland", "wayland-1", (1650, "sway", "/usr/bin/sway"), [
        ("Sway", "swaymsg -t get_version", "running compositor", "sway version 1.10.1\n", None),
        ("Sway", "sway --version", "installed program", "sway version 1.10.1\n", None),
        ("Sway", "swaymsg -r -t get_version", "running compositor", as_json, None),
    ], uid=uid)
    kernel_input(c, ("0660", 0, 995), runs_as=(uid, uid, (4, 27, 995, uid)), more_devices=[
        ("Example Travel Keyboard", "0005", "0220", "a4:5e:60:c1:9b:02",
         "/devices/virtual/misc/uhid/0005:004C:0220.0003/input/input19", ["kbd", "event19"]),
    ])
    logind(c, [
        ("4", uid, user, "seat0", "_34", True, "active", False, "wayland", "user"),
        ("c2", 1002, "otheruser", "seat0", "c2", False, "online", False, "wayland", "user"),
    ])
    registry(c, WLROOTS_GLOBALS)
    portal(c, ":1.42", [("ScreenCast", 4)] + COMMON_PORTALS, {},
           [("desktop.wlr", ":1.107"), ("desktop.gtk", ":1.42")],
           [(f"/home/{user}/.local/share/xdg-desktop-portal/portals/custom.portal",
             "desktop.wlr", ["ScreenCast"], ["sway"])])
    client = {
        "id": 34, "type": "PipeWire:Interface:Client", "version": 3,
        "permissions": ["r", "w", "x", "m"],
        "info": {"change-mask": ["props"], "props": {
            "application.name": "saturn-deskbar",
            "application.process.binary": "deskbar",
            "application.language": "sv_SE.UTF-8",
            "core.name": f"pipewire-{user}-2291",
            "application.process.user": user,
            "application.process.host": host,
            "application.process.machine-id": machine_id,
            "application.process.session-id": "4",
            "application.process.id": 2291,
            "pipewire.sec.uid": uid,
            "pipewire.sec.gid": uid,
            "pipewire.sec.pid": 2291,
            "config.name": f"/home/{user}/.config/pipewire/client.conf",
            "config.overrides": {f"/home/{user}/.config/pipewire/filter.conf": "loaded"},
            "library.version": "1.4.2.1",
            "module.author": "Ada Example <Ada.Example@mail.example.org>",
            "machine.uuid": "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0",
            "systemd.unit": f"user@{uid}.service",
            "systemd.slice": f"user-{uid}.slice",
            "systemd.scope": "session-4.scope",
            "last.error": f"the connection :1.107 did not answer (UID={uid} GID={uid})",
            "object.id": 34, "object.serial": 61}},
    }
    headset = node(52, "bluez_output.A4_5E_60_C1_9B_02.1", "Audio/Sink", "suspended", {
        "api.bluez5.address": "A4:5E:60:C1:9B:02",
        "node.description": "Mlindqvist on SATURN-DESK",
    })
    stream = node(57, "deskbar-playback", "Stream/Output/Audio", "running", {
        "media.name": "Evening Mix - Example Quartet",
        "rtp.destination.ip": "192.0.2.20",
        "rtp.source.ip": "fe80::a65e:60ff:fec1:9b02",
    })
    pipewire_graph(c, "1.2.7", user, host, [client, headset, stream])
    c.not_run("pipewire-profiler", "not_available",
              "it needs the pw-profiler program, and this session has none")
    c.begin("ext-image-copy")
    c.end("failed", f"creating the shared-memory buffer in /run/user/{uid}: No space left on device",
          advance=2_100_000)
    c.begin("wlr-screencopy")
    c.end("failed", "creating the file behind the capture buffer: No space left on device "
          "(os error 28)", advance=1_900_000)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    # The identifier KWin gives an output, as its device object sends it.
    c.begin("kde-output-device")
    c.record("device.uuid", m(("device", u32(71)),
                              ("uuid", s("7c1d9e42-5b3a-4f08-9a6d-c2e4f6081b35"))),
             kind="event", advance=3_000,
             resource={"kind": "output", "id": 71, "phase": "updated"})
    c.end()
    c.write("redaction.json", 19_300_000)


# ── The draft remote desktop server interface ───────────────────────────────

RD_NAME = "org.freedesktop.RemoteDesktop1"
RD_NAME_IN_TEXT = "org.freedesktop.RemoteDesktop"
RD_ROOT = "/org/freedesktop/RemoteDesktop1"
RD_BY_IMPLEMENTATIONS = "the implementations read on 2026-11-27"
RD_BY_TEXT = "the text of the draft"

VARDICT = "a{sv}"

# The standard interfaces every object lists, as (name, methods, properties, signals).
RD_STANDARD = [
    ("org.freedesktop.DBus.Properties",
     [("Get", [("interface_name", "s", "in"), ("property_name", "s", "in"),
               ("value", "v", "out")]),
      ("GetAll", [("interface_name", "s", "in"), ("properties", VARDICT, "out")])],
     [],
     [("PropertiesChanged", [("interface_name", "s", None), ("changed_properties", VARDICT, None),
                             ("invalidated_properties", "as", None)])]),
    ("org.freedesktop.DBus.Introspectable",
     [("Introspect", [("xml_data", "s", "out")])], [], []),
]

# The four interfaces as the draft declares them at the commit the lens names.
RD_DRAFT = {
    RD_NAME: (
        [("CreateSession", [("options", VARDICT, "in"), ("session_options", VARDICT, "in"),
                            ("path", "o", "out")])],
        [("Version", "u", "read"), ("Capabilities", VARDICT, "read")],
        []),
    RD_NAME + ".Session": (
        [("Destroy", [("options", VARDICT, "in")]),
         ("ConnectToEIS", [("options", VARDICT, "in"), ("fd", "h", "out")]),
         ("CreateVirtualMonitor", [("options", VARDICT, "in"), ("path", "o", "out")]),
         ("EnableClipboard", [("path", "o", "out")])],
        [("Options", VARDICT, "readwrite"), ("Attributes", VARDICT, "read"),
         ("Version", "u", "read")],
        [("Destroyed", [("options", VARDICT, "in")])]),
    RD_NAME + ".Monitor": (
        [("Remove", []),
         ("OpenPipeWireStream", [("options", VARDICT, "in"), ("id", "s", "out"),
                                 ("info", VARDICT, "out")]),
         ("ClosePipeWireStream", [("id", "s", "in")])],
        [("CursorModes", "au", "read"), ("Attributes", VARDICT, "read"), ("Version", "u", "read")],
        [("Removed", [("options", VARDICT, "in")])]),
    RD_NAME + ".Clipboard": (
        [("Destroy", []),
         ("SetSelection", [("options", VARDICT, "in")]),
         ("SelectionWrite", [("serial", "u", "in"), ("options", VARDICT, "in"),
                             ("fd", "h", "out")]),
         ("SelectionWriteDone", [("serial", "u", "in"), ("success", "b", "in"),
                                 ("options", VARDICT, "in")]),
         ("SelectionRead", [("mime_type", "s", "in"), ("fd", "h", "out"),
                            ("options", VARDICT, "in")])],
        [("SupportedTypes", "au", "read"), ("Version", "u", "read")],
        [("SelectionOwnerChanged", [("options", VARDICT, "in")]),
         ("SelectionTransfer", [("mime_type", "s", "in"), ("serial", "u", "in"),
                                ("options", VARDICT, "in")])]),
}


def rd_member(name, args):
    def arg(arg_name, kind, direction):
        pairs = [("name", s(arg_name)), ("type", s(kind))]
        if direction is not None:
            pairs.append(("direction", s(direction)))
        return m(*pairs)
    return m(("name", s(name)), ("args", lst([arg(*a) for a in args])))


def rd_bus_name(c, name, named_by, owner, activatable=None):
    pairs = [("bus", s("session")), ("bus_name", s(name)), ("named_by", s(named_by)),
             ("has_owner", b(owner is not None)),
             ("owner", s(owner) if owner is not None else "null")]
    if owner is None:
        pairs.append(("activatable", b(activatable)))
    c.record("bus_name", m(*pairs), advance=310_000)


def rd_object(c, path, interfaces, children, properties):
    """`interfaces` is a list of (name, methods, properties, signals); `properties` maps an
    interface to the values `GetAll` returned, or to the reason they were not read."""
    c.record("object", m(
        ("bus_name", s(RD_NAME)), ("path", s(path)),
        ("interfaces", lst([s(name) for name, *_ in interfaces])),
        ("children", lst([s(child) for child in children])),
    ), advance=420_000)
    for name, methods, props, signals in interfaces:
        c.record("interface", m(
            ("bus_name", s(RD_NAME)), ("path", s(path)), ("interface", s(name)),
            ("methods", lst([rd_member(*method) for method in methods])),
            ("properties", lst([m(("name", s(n)), ("type", s(t)), ("access", s(a)))
                                for n, t, a in props])),
            ("signals", lst([rd_member(*signal) for signal in signals])),
        ), advance=2_000)
        if name in properties:
            read = properties[name]
            c.record("properties", m(
                ("bus_name", s(RD_NAME)), ("path", s(path)), ("interface", s(name)),
                ("properties", m(*read) if isinstance(read, list) else not_read(read)),
            ), advance=380_000)


def rd_session_files(c, session_desktop, entries):
    c.record("session_variable", m(
        ("name", s("XDG_SESSION_DESKTOP")),
        ("value", s(session_desktop) if session_desktop else not_read("the variable is not set")),
        ("source", s("environment variable of this process")),
    ), advance=4_000)
    for path, value in entries:
        c.record("session_entry", m(
            ("path", s(path)), ("group", s("Desktop Entry")),
            ("key", s("X-RemoteDesktop1-Supported")),
            ("value", s(value) if value is not None else "null"),
        ), advance=60_000)


def rd_capture(host, machine, boot, start_ns, timestamp):
    c = Capture(host, machine, boot, start_ns, timestamp)
    c.environment = environment("wayland-0", 1000, ["wayland_socket", "session_bus", "system_bus"])
    c.begin("remote-desktop-interface")
    return c


def remote_desktop_interface_as_drafted():
    """A service that exports what the draft defines, while a remote desktop
    service holds a session with one monitor and the clipboard enabled. What
    `dsisee session remote-desktop` writes: one dissector."""
    c = rd_capture("example-platform", "9a3c5e7f1b2d4c6e8f0a1b3c5d7e9f02",
                   "3f1d7b90-5a2c-4e68-9b47-c1d0e6a85f34", 9_410_000_000_000,
                   "2026-11-25T11:20:14.662018431+00:00")
    rd_bus_name(c, RD_NAME, RD_BY_IMPLEMENTATIONS, ":1.52")

    def draft(name):
        return (name, *RD_DRAFT[name])

    session = RD_ROOT + "/Session/u1"
    rd_object(c, RD_ROOT, RD_STANDARD + [draft(RD_NAME)], ["Session"],
              {RD_NAME: [("Capabilities", m(("persistence", b(True)))), ("Version", u32(1))]})
    rd_object(c, RD_ROOT + "/Session", RD_STANDARD[1:], ["u1"], {})
    rd_object(c, session, RD_STANDARD + [draft(RD_NAME + ".Session")], ["m0", "clipboard"],
              {RD_NAME + ".Session": [("Attributes", m(("has-control", b(True)))),
                                      ("Options", m(("disable-animations", b(False)))),
                                      ("Version", u32(1))]})
    rd_object(c, session + "/m0", RD_STANDARD + [draft(RD_NAME + ".Monitor")], [],
              {RD_NAME + ".Monitor": [
                  ("Attributes", m(("owned", b(True)), ("name", s("Virtual-1")))),
                  ("CursorModes", lst([u32(1), u32(2), u32(4)])), ("Version", u32(1))]})
    rd_object(c, session + "/clipboard", RD_STANDARD + [draft(RD_NAME + ".Clipboard")], [],
              {RD_NAME + ".Clipboard":
               "refused: reading the properties of org.freedesktop.RemoteDesktop1.Clipboard: "
               "org.freedesktop.DBus.Error.AccessDenied: only the peer that created the session "
               "may read this"})
    rd_bus_name(c, RD_NAME_IN_TEXT, RD_BY_TEXT, None, activatable=False)
    rd_session_files(c, "example", [
        ("/usr/share/wayland-sessions/example.desktop", "true"),
        ("/usr/share/wayland-sessions/example-classic.desktop", None),
    ])
    c.end()
    c.write("remote-desktop-interface-as-drafted.json", 4_300_000)


def remote_desktop_interface_other_revision():
    """A service whose root interface is of another revision than the draft
    the lens holds: `AccessModes` and no `Capabilities`, as one implementation
    read on 2026-11-27 has it. No remote desktop service holds a session, so
    only the root object is there."""
    c = rd_capture("example-other", "c4e6a8b0d2f41357a9c1e3b5d7f90b24",
                   "8b2e4f60-1c3d-4a5e-b7f9-0d2c4e6a8b13", 5_730_000_000_000,
                   "2026-11-25T13:48:02.207553919+00:00")
    rd_bus_name(c, RD_NAME, RD_BY_IMPLEMENTATIONS, ":1.18")
    methods, _, signals = RD_DRAFT[RD_NAME]
    root = (RD_NAME, methods, [("AccessModes", "au", "read"), ("Version", "u", "read")], signals)
    rd_object(c, RD_ROOT, RD_STANDARD + [root], [],
              {RD_NAME: [("AccessModes", lst([u32(1)])), ("Version", u32(1))]})
    rd_bus_name(c, RD_NAME_IN_TEXT, RD_BY_TEXT, None, activatable=False)
    rd_session_files(c, "example-other", [
        ("/usr/share/wayland-sessions/example-other.desktop", None),
    ])
    c.end()
    c.write("remote-desktop-interface-other-revision.json", 2_900_000)


def remote_desktop_interface_absent():
    """A desktop on which neither name has an owner, which is every desktop
    that does not implement the draft."""
    c = rd_capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 4_390_000_000_000,
                   "2026-11-20T09:17:01.050771208+00:00")
    rd_bus_name(c, RD_NAME, RD_BY_IMPLEMENTATIONS, None, activatable=False)
    rd_bus_name(c, RD_NAME_IN_TEXT, RD_BY_TEXT, None, activatable=False)
    rd_session_files(c, None, [("/usr/share/wayland-sessions/sway.desktop", None)])
    c.end()
    c.write("remote-desktop-interface-absent.json", 1_800_000)


# The globals KWin 6.8.2 advertised on 2026-11-27, in its order: The output
# device registry in the place of one kde_output_device_v2 for each output,
# no wlroots data-control and no virtual input protocol.
KWIN_6_8_GLOBALS = [
    ("wl_compositor", 6), ("zwp_tablet_manager_v2", 2),
    ("zwp_keyboard_shortcuts_inhibit_manager_v1", 1), ("xdg_session_manager_v1", 1),
    ("zxdg_decoration_manager_v1", 2), ("wp_viewporter", 1),
    ("wp_security_context_manager_v1", 1), ("wp_fractional_scale_manager_v1", 1),
    ("wl_shm", 2), ("wl_seat", 11), ("zwp_pointer_gestures_v1", 3),
    ("zwp_pointer_constraints_v1", 1), ("zwp_relative_pointer_manager_v1", 1),
    ("wl_data_device_manager", 3), ("ext_data_control_manager_v1", 1),
    ("wp_cursor_shape_manager_v1", 2), ("zwp_primary_selection_device_manager_v1", 1),
    ("org_kde_kwin_idle", 1), ("zwp_idle_inhibit_manager_v1", 1), ("ext_idle_notifier_v1", 2),
    ("org_kde_plasma_shell", 8), ("org_kde_kwin_appmenu_manager", 2),
    ("org_kde_kwin_server_decoration_palette_manager", 1),
    ("org_kde_plasma_window_management", 21), ("org_kde_plasma_virtual_desktop_management", 4),
    ("org_kde_plasma_activation_feedback", 1), ("org_kde_kwin_shadow_manager", 2),
    ("org_kde_kwin_dpms_manager", 1), ("org_kde_kwin_server_decoration_manager", 1),
    ("kde_output_management_v2", 22), ("kde_output_device_registry_v2", 26),
    ("zxdg_output_manager_v1", 3), ("wl_subcompositor", 1), ("zxdg_exporter_v2", 1),
    ("zxdg_importer_v2", 1), ("xdg_activation_v1", 1), ("kde_lockscreen_overlay_v1", 1),
    ("wp_content_type_manager_v1", 1), ("wp_tearing_control_manager_v1", 1),
    ("xdg_toplevel_drag_manager_v1", 1), ("xdg_toplevel_icon_manager_v1", 1),
    ("kde_screen_edge_manager_v1", 1), ("wp_presentation", 2), ("wp_color_manager_v1", 3),
    ("xdg_wm_dialog_v1", 1), ("kde_external_brightness_v1", 3), ("wp_alpha_modifier_v1", 1),
    ("wl_fixes", 1), ("wp_fifo_manager_v1", 1), ("wp_single_pixel_buffer_manager_v1", 1),
    ("xdg_toplevel_tag_manager_v1", 1), ("wp_color_representation_manager_v1", 1),
    ("wp_pointer_warp_v1", 1), ("ext_background_effect_manager_v1", 1),
    ("org_kde_kwin_fake_input", 6), ("zwp_linux_dmabuf_v1", 6), ("xdg_wm_base", 6),
    ("zwlr_layer_shell_v1", 5), ("org_kde_kwin_keystate", 5), ("wl_output", 4),
    ("wp_drm_lease_device_v1", 1), ("kde_output_order_v1", 1),
    ("wp_linux_drm_syncobj_manager_v1", 1), ("zwp_text_input_manager_v2", 1),
    ("zwp_text_input_manager_v3", 2), ("zkde_screencast_unstable_v1", 6),
    ("xdg_system_bell_v1", 1),
]

NO_KDE_OUTPUT_DEVICE = ("the compositor does not advertise kde_output_device_v2, the interface "
                        "KWin describes each output through")


def kwin_idle_session(c, kwin_version, globals_, output_devices, kscreen_activatable,
                      wl_output_global=None):
    """What a default `observe` writes on a KWin session just after it
    started: Nothing had called the portal, so its name has no owner and the
    bus lists it as one it can start, and only the permission store runs.
    `output_devices` writes the outcome of the kde-output-device dissector.
    The `wl_output` global has the registry's name for it unless one is given."""
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    identity(c, "KDE", "wayland", "wayland-1",
             (1312, "kwin_wayland", "/usr/bin/kwin_wayland"),
             [("KWin", "kwin_wayland --version", "installed program",
               f"kwin {kwin_version}\n", None)])
    libei_install(c, {}, {"libei": "1.6.0", "libeis": "1.6.0"})
    logind(c, [
        ("1", 1000, "tester", "seat0", "_31", True, "active", False, "wayland", "user"),
    ])
    registry(c, globals_)
    portal(c, None, [], {}, [("PermissionStore", ":1.22")],
           [("/usr/share/xdg-desktop-portal/portals/kde.portal", "desktop.kde",
             ["Access", "Account", "AppChooser", "Background", "Email", "FileChooser", "Inhibit",
              "Print", "ScreenCast", "Screenshot", "RemoteDesktop", "Settings",
              "DynamicLauncher", "GlobalShortcuts", "InputCapture", "Clipboard", "Wallpaper",
              "Usb"], ["KDE"])],
           activatable=True)
    c.begin("remote-desktop-interface")
    rd_bus_name(c, RD_NAME, RD_BY_IMPLEMENTATIONS, None, activatable=False)
    rd_bus_name(c, RD_NAME_IN_TEXT, RD_BY_TEXT, None, activatable=False)
    rd_session_files(c, None, [("/usr/share/wayland-sessions/plasma.desktop", None)])
    c.end()
    audio_graph(c, "1.4.2", "tester", c.host, "suspended", False)
    profiler(c, 0)
    not_available(c, "ext-image-copy",
                  "the compositor does not advertise ext_image_copy_capture_manager_v1")
    not_available(c, "wlr-screencopy", NO_SCREENCOPY)
    c.begin("ext-data-control")
    c.record("global_bound", m(("interface", s("ext_data_control_manager_v1")),
                               ("version", u32(1))))
    c.record("get_data_device", m(("seat_global", u32(11))), kind=OP,
             stamps=[c.stamp("requested")])
    c.record("seat_name", m(("seat_global", u32(11)), ("name", s("seat0"))), kind="event")
    for member in ("selection", "primary_selection"):
        c.record(member, m(("seat_global", u32(11)), ("offer", {"null": None}),
                           ("initial", b(True))), kind="event", advance=3_000)
    c.end()
    not_available(c, "wlr-data-control", NO_WLR_DATA_CONTROL)
    if wl_output_global is None:
        wl_output_global = global_of(globals_, "wl_output")
    wayland_outputs(c, [(wl_output_global, "Virtual-1", 1280, 800, 74994, 1, (1280, 800))])
    not_available(c, "wlr-output-management", NO_WLR_OUTPUT)
    output_devices(c)
    display_service_unowned(c, MUTTER_SERVICE, False)
    display_service_unowned(c, KSCREEN_SERVICE, kscreen_activatable)
    c.not_run("portal-screencast", "skipped", DIALOG_SKIPPED)
    c.not_run("eis", "skipped", DIALOG_SKIPPED)
    c.not_run("portal-clipboard", "skipped", DIALOG_SKIPPED)


def global_of(globals_, interface):
    """The registry's name for an interface, as `registry` numbers them."""
    return [name for name, _ in globals_].index(interface) + 1


def kde_portal_idle():
    """KWin 6.8.2 just after the session started, as a default `observe` wrote
    it on 2026-11-27 with a build that read kde_output_device_v2 only: Nothing
    had called the portal, so its name has no owner and the bus lists it as
    one it can start. Only the permission store runs. Neither display
    configuration service is on the bus or startable, and the compositor
    advertises the output device registry in the place of a device global."""
    c = Capture("example-plasma-new", "7d15b3f08c2a4e69a1d4f6c8e0b29a37",
                "c92a4e16-8d3b-47f5-a0c6-5e7f9b1d3a48", 142_690_000_000,
                "2026-11-27T12:10:44.318662407+00:00")
    kwin_idle_session(c, "6.8.2", KWIN_6_8_GLOBALS,
                      lambda c: not_available(c, "kde-output-device", NO_KDE_OUTPUT_DEVICE),
                      False, wl_output_global=64)
    c.write("kde-portal-idle.json", 30_900_000)


# KWin 6.5.6 advertises one kde_output_device_v2 for each output and no
# registry of them.
KWIN_6_5_GLOBALS = [
    ("kde_output_management_v2", 16) if name == "kde_output_management_v2" else (name, version)
    for name, version in KWIN_6_8_GLOBALS if name != "kde_output_device_registry_v2"
] + [("kde_output_device_v2", 16)]

KDE_MODES = [(1280, 800, 74994), (1024, 768, 60004)]


def kde_output_devices(c, globals_, version):
    """The kde-output-device dissector on a KWin session with one output.
    Where the compositor advertises the output device registry, the device is
    the object the registry hands out and has that object's number. Where it
    advertises a kde_output_device_v2 global for each output, the device has
    the global's. `version` is the version both sides have of the interface
    that was bound."""
    interfaces = [name for name, _ in globals_]
    through_registry = "kde_output_device_registry_v2" in interfaces
    bound = "kde_output_device_registry_v2" if through_registry else "kde_output_device_v2"
    device = 4278190080 if through_registry else global_of(globals_, bound)
    first_mode = device + 1 if through_registry else 4278190080
    resource = {"kind": "output", "id": device, "phase": "updated"}
    c.begin("kde-output-device")
    for interface, at in ((bound, version), ("kde_output_order_v1", 1)):
        c.record("global_bound", m(("interface", s(interface)), ("version", u32(at)),
                                   ("advertised_version", u32(at)),
                                   ("global", u32(global_of(globals_, interface)))))
    if through_registry:
        c.record("registry.output", m(("device", u32(device))), kind="event", advance=3_000,
                 resource={"kind": "output", "id": device, "phase": "created"})
    event = lambda member, *pairs: c.record(member, m(*pairs), kind="event", advance=3_000,
                                            resource=resource)
    event("device.scale", ("device", u32(device)), ("factor", f64(1.0)))
    event("device.name", ("device", u32(device)), ("name", s("Virtual-1")))
    for place, (width, height, refresh) in enumerate(KDE_MODES):
        mode = first_mode + place
        event("device.mode", ("device", u32(device)), ("mode", u64(mode)))
        event("mode.size", ("mode", u64(mode)), ("device", u32(device)), ("width", i32(width)),
              ("height", i32(height)))
        event("mode.refresh", ("mode", u64(mode)), ("device", u32(device)),
              ("refresh", i32(refresh)))
    event("device.current_mode", ("device", u32(device)), ("mode", u64(first_mode)))
    event("device.enabled", ("device", u32(device)), ("enabled", i32(1)))
    event("device.done", ("device", u32(device)))
    c.record("order.output", m(("output_name", s("Virtual-1"))), kind="event", advance=3_000)
    c.record("order.done", m(), kind="event", advance=3_000)
    c.end()


def kde_device_globals():
    """KWin 6.5.6 with the outputs read, in the shape of the capture of
    2026-11-27: One kde_output_device_v2 global for the one output, bound and
    listened to, and the KScreen service idle and startable."""
    c = Capture("example-plasma", "3b8e1d47a0c94f26b5d7e9a1c3f50284",
                "5a0d7c31-e4b9-4f82-9c16-2d8f0a6b4e73", 37_640_000_000,
                "2026-11-27T14:02:11.704518263+00:00")
    kwin_idle_session(c, "6.5.6", KWIN_6_5_GLOBALS,
                      lambda c: kde_output_devices(c, KWIN_6_5_GLOBALS, 16), True)
    c.write("kde-device-globals.json", 21_400_000)


def kde_device_registry():
    """KWin 6.8.2 with the outputs read, in the shape of the capture of
    2026-11-27: No device global, and the one output's device handed out by
    kde_output_device_registry_v2. The KScreen service is not on the bus and
    the bus cannot start it."""
    c = Capture("example-plasma-new", "7d15b3f08c2a4e69a1d4f6c8e0b29a37",
                "c92a4e16-8d3b-47f5-a0c6-5e7f9b1d3a48", 148_100_000_000,
                "2026-11-27T12:13:12.640275518+00:00")
    kwin_idle_session(c, "6.8.2", KWIN_6_8_GLOBALS,
                      lambda c: kde_output_devices(c, KWIN_6_8_GLOBALS, 26), False)
    c.write("kde-device-registry.json", 24_400_000)



# ── Input to pixels: Marked frames, and captures that read them ─────────────

MARKER_PERIOD_NS = 16_666_666
OWN_POOL = "the instrument's own wl_shm pool, read through the file behind it"
NOT_DECODABLE = ("a marker's finder rows and rails were found, and the cells between them carry "
                 "no valid check value")
US_KEYMAP = ("xkb_keymap {\n\txkb_keycodes { include \"evdev+aliases(qwerty)\" };\n"
             "\txkb_types { include \"complete\" };\n\txkb_compat { include \"complete\" };\n"
             "\txkb_symbols { include \"pc+us+inet(evdev)\" };\n"
             "\txkb_geometry { include \"pc(pc105)\" };\n};\n")


def at(c, when):
    """Move a capture's clock to `when`, which no record before it is later than."""
    assert when >= c.now, (when, c.now)
    c.now = when


def window_opening(c, title, app_id, emitter, pattern, activated=True):
    """A window of the toolkit being asked for and configured, as it records it."""
    c.record("window_requested", m(
        ("title", s(title)), ("app_id", s(app_id)), ("fullscreen", b(False)),
        ("presentation_feedback", b(True)),
        ("markers", m(("emitter", s(emitter)), ("pattern", s(pattern)), ("cell_px", u32(24)))),
    ), kind="event", advance=1_500_000)
    c.record("presentation_clock", m(("clock_id", u32(1))), kind="event", advance=90_000)


def window_configured(c, activated=True):
    states = [s("activated")] if activated else []
    c.record("configured", m(("first", b(True)), ("width", u32(640)), ("height", u32(360)),
                             ("states", lst(states))), kind="event", advance=3_300_000)


def frame_told(c, commit, requested, callback_after, shown_after, told_after, discarded=False):
    """What a window is told of a frame it committed at `requested`: The frame
    callback, and the feedback that says when the compositor presented it, on
    the clock the compositor named, or that it did not."""
    at(c, requested + callback_after)
    time_ms = (requested + callback_after) // 1_000_000 % 2**32
    c.record("frame_callback", m(("commit", u64(commit)), ("time_ms", u32(time_ms))),
             kind="event", advance=0,
             stamps=[c.stamp("time", time_ms * 1_000_000, clock="compositor_monotonic"),
                     c.stamp("observed")])
    at(c, requested + told_after)
    if discarded:
        c.record("discarded", m(("commit", u64(commit))), kind="event", advance=0)
        return
    c.record("presented", m(
        ("commit", u64(commit)), ("clock_id", u32(1)), ("refresh_ns", u32(MARKER_PERIOD_NS)),
        ("sequence", u64(431_000 + commit)), ("flags", u32(1)),
    ), kind="event", advance=0, stamps=[
        c.stamp("presented", requested + shown_after, clock="kernel_monotonic"),
        c.stamp("observed"),
    ])


def marker_read(c, serial, outcome, counter=None, emitter=None, took=350_000, copied=403_200,
                place=(24, 24), reason=None):
    """What a capture read of one buffer's pixels, in the frame's batch."""
    started = c.now + 60_000
    pairs = [("outcome", s(outcome))]
    found = m(("x", u32(place[0])), ("y", u32(place[1])), ("width", u32(168)),
              ("height", u32(168)))
    if outcome == "decoded":
        pairs += [("counter", u32(counter)), ("emitter", s(emitter)), ("found_at", found),
                  ("confidence", {"f64": 1.0}), ("orientation", s("as_stored"))]
    elif outcome == "not_decodable":
        pairs += [("found_at", found), ("confidence", {"f64": 0.118}),
                  ("reason", s(NOT_DECODABLE))]
    elif outcome == "not_read":
        pairs += [("reason", s(reason))]
    pairs += [("memory", s(OWN_POOL)), ("pixel_format", s("Xrgb8888")),
              ("bytes_copied", u64(copied))]
    at(c, started + took)
    c.record("marker_read", m(*pairs), kind="derived", advance=0, batch_ref=serial,
             resource={"kind": "frame", "id": serial, "phase": "updated"},
             stamps=[c.stamp("read_started", started), c.stamp("observed")])


WHOLE_BUFFER = 2560 * 4 * 1440


def marked_screencopy(c, frames):
    """A capture through wlr-screencopy that read each frame's pixels. `frames`
    is, for each frame, when its ready event arrived, when the compositor says
    it presented it, and what the reading gave: (outcome, counter, emitter)."""
    width, height, output = 2560, 1440, 42
    c.begin("wlr-screencopy")
    out = {"kind": "output", "id": output, "phase": "updated"}
    c.record("wl_output.name", m(("name", s("DP-1"))), kind="event", advance=700_000,
             resource=out)
    c.record("wl_output.description", m(("description", s("Example Display 27 (DP-1)"))),
             kind="event", advance=1_000, resource=out)
    c.record("pixel_reading", m(
        ("on", b(True)), ("looks_for", s("a screen marker in each buffer")),
        ("keeps", s("the counter decoded, the emitter, where the marker was found and a "
                    "confidence; no pixel")),
        ("memory", s(OWN_POOL)),
    ), kind=OP, advance=30_000, stamps=[c.stamp("observed")])
    searched = False
    for serial, (ready_at, presented, (outcome, counter, emitter)) in enumerate(frames):
        frame = {"kind": "frame", "id": serial, "phase": "updated"}
        about = {"batch_ref": serial, "correlation": {"id": serial}, "resource": frame}
        c.record("capture_output", m(
            ("output_global", u32(output)), ("output_name", s("DP-1")),
            ("overlay_cursor", b(False)),
        ), kind=OP, advance=110_000, batch_ref=serial, correlation={"id": serial},
            resource={"kind": "frame", "id": serial, "phase": "created"})
        c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("buffer", m(("format", s("Xrgb8888")), ("width", u32(width)),
                             ("height", u32(height)), ("stride", u32(width * 4))),
                 kind="event", advance=310_000, **about)
        c.record("linux_dmabuf", m(("fourcc", u32(0x34325258)), ("width", u32(width)),
                                   ("height", u32(height))), kind="event", advance=1_000, **about)
        c.record("buffer_done", m(), kind="event", advance=1_000, **about)
        if serial == 0:
            # A capture of a build that says what its buffers are: The kind
            # and the size on the buffer, and the kind on each copy request.
            # The fixtures of wlr_screencopy() above are of a build before it.
            c.record("create_buffer", m(
                ("buffer_kind", s("shm")),
                ("width", u32(width)), ("height", u32(height)), ("stride", u32(width * 4)),
                ("format", s("Xrgb8888")), ("size", u64(width * 4 * height)),
            ), kind=OP, advance=2_300_000)
            c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("copy" if serial == 0 else "copy_with_damage", m(("buffer_kind", s("shm"))),
                 kind=OP, advance=40_000, **about)
        c.records[-1]["stamps"] = [c.stamp("requested")]
        at(c, ready_at - 5_000)
        c.record("flags", m(("flags", s("Value(Flags(0x0))"))), kind="event", advance=0, **about)
        if serial > 0:
            c.record("damage", m(("x", u32(0)), ("y", u32(0)), ("width", u32(216)),
                                 ("height", u32(216))), kind="event", advance=2_000, **about)
        at(c, ready_at)
        c.record("ready", m(
            ("tv_sec_hi", u32(0)), ("tv_sec_lo", u32(presented // 1_000_000_000)),
            ("tv_nsec", u32(presented % 1_000_000_000)),
        ), kind="event", advance=0, **about)
        c.records[-1]["stamps"] = [
            c.stamp("observed"),
            c.stamp("presentation", presented, clock="compositor_monotonic"),
        ]
        # The whole buffer is copied until a marker has been found, and after
        # that the rows the marker was in.
        whole = not searched or outcome != "decoded"
        marker_read(c, serial, outcome, counter, emitter,
                    took=1_900_000 if whole else 350_000,
                    copied=WHOLE_BUFFER if not searched else
                    403_200 + (WHOLE_BUFFER if outcome != "decoded" else 0))
        searched = searched or outcome == "decoded"
    c.end()


# The animation: Fifteen frames at 60 a second, one tick missed by a late
# wake, and one frame the compositor replaced before it was shown.
ANIMATION_START = 7_000_000_000_000
ANIMATION_SCHEDULE = ANIMATION_START + 7_000_000
ANIMATION_COMMITS = 15
ANIMATION_MISSED_TICK = 5
ANIMATION_DISCARDED = 12
# Presented, and in no buffer of the capture: The route's to answer for.
ANIMATION_DROPPED = 7
ANIMATION_NOT_DECODABLE = 10


def animation_commit_at(commit):
    """When the animation committed a frame: Just after its tick was due, and
    later for the tick after the one it slept through."""
    tick = commit if commit < ANIMATION_MISSED_TICK else commit + 1
    due = ANIMATION_SCHEDULE + tick * MARKER_PERIOD_NS
    late = 450_000 if tick == ANIMATION_MISSED_TICK + 1 else 60_000
    return tick, due, due + late


def sway_screen_animate():
    """What `dsido screen animate --duration 1` wrote on Sway, cut to its first
    fifteen frames: Each commit with the tick it is for and its marker, each
    frame callback and presentation feedback, a tick the instrument slept
    through, and a frame the compositor did not present."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, ANIMATION_START,
                "2026-11-27T14:20:07.281904415+00:00")
    c.says_pixel_reading = True
    # CLOCK_MONOTONIC, which is also the id the compositor names below: The
    # pair of this capture and the next is the one whose presentation times
    # are on the instrument's clock by check.
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("animate-screen")
    window_opening(c, "dsido screen animate", "dsido-screen-animate", "animation", "marker")
    window_configured(c)
    c.record("action", m(
        ("action", s("animate")), ("rate_hz", u32(60)), ("period_ns", u64(MARKER_PERIOD_NS)),
        ("pattern", s("marker")), ("duration_ms", u64(1000)),
    ), kind=OP, advance=150_000, stamps=[c.stamp("observed")])
    pending = []
    for commit in range(ANIMATION_COMMITS):
        tick, due, requested = animation_commit_at(commit)
        # What the compositor said of the frames before this one arrives first.
        while pending and pending[0][1] + 11_000_000 <= requested:
            earlier, was_at = pending.pop(0)
            frame_told(c, earlier, was_at, 9_000_000, 10_200_000, 11_000_000,
                       discarded=earlier == ANIMATION_DISCARDED)
        if tick == ANIMATION_MISSED_TICK + 1:
            missed_due = ANIMATION_SCHEDULE + ANIMATION_MISSED_TICK * MARKER_PERIOD_NS
            at(c, missed_due + 17_100_000)
            c.record("deadline_missed", m(
                ("first_tick", u64(ANIMATION_MISSED_TICK)), ("ticks", u64(1)),
                ("reason", s("woke_late")), ("late_by_ns", u64(17_100_000)),
            ), kind="event", advance=0, stamps=[c.stamp("deadline", missed_due),
                                                c.stamp("observed")])
        at(c, requested)
        c.record("commit", m(("commit", u64(commit)), ("tick", u64(tick)),
                             ("marker", u64(commit))),
                 kind=OP, advance=0, stamps=[c.stamp("deadline", due), c.stamp("requested")])
        if commit == 0:
            c.record("surface_enter", m(("output_global", u32(42))), kind="event",
                     advance=700_000)
        pending.append((commit, requested))
    for earlier, was_at in pending:
        frame_told(c, earlier, was_at, 9_000_000, 10_200_000, 11_000_000,
                   discarded=earlier == ANIMATION_DISCARDED)
    c.record("animation_ended", m(("how", s("duration_elapsed")),
                                  ("commits", u64(ANIMATION_COMMITS))),
             kind="event", advance=240_000_000)
    c.end()
    c.write("sway-screen-animate.json", 9_800_000, tool="dsido")


def sway_capture_markers():
    """What `dsisee capture probe --read-markers` wrote on Sway while the
    animation of the fixture above ran, on the same machine and boot: A first
    frame from before the window opened, and then a frame for each frame of
    the animation the compositor presented, but for one. One buffer showed the
    marker with the pointer over it."""
    start = ANIMATION_START - 1_000_000_000
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, start,
                "2026-11-27T14:20:08.530118204+00:00")
    c.says_pixel_reading = True
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    frames = [(start + 24_000_000, start + 21_500_000, ("not_found", None, None))]
    for commit in range(ANIMATION_COMMITS):
        if commit in (ANIMATION_DROPPED, ANIMATION_DISCARDED):
            continue
        _, _, requested = animation_commit_at(commit)
        outcome = "not_decodable" if commit == ANIMATION_NOT_DECODABLE else "decoded"
        frames.append((requested + 12_400_000 + commit * 20_000, requested + 10_200_000,
                       (outcome, commit, "animation")))
    marked_screencopy(c, frames)
    c.write("sway-capture-markers.json", 71_300_000)


# The input path: Two keys typed through the wlroots virtual keyboard, a
# witness that answers each event with a marked frame, and a capture.
GLASS_WITNESS_START = 8_000_000_000_000
GLASS_INJECT_START = GLASS_WITNESS_START + 3_000_000_000
GLASS_STEPS = [(35, "h", "pressed"), (35, "h", "released"),
               (23, "i", "pressed"), (23, "i", "released")]


def glass_step_at(seq):
    """When a step was requested, and when its event reached the witness."""
    requested = GLASS_INJECT_START + 40_000_000 + seq * 12_000_000
    return requested, requested + 1_800_000 + seq * 30_000


def glass_commit_at(commit):
    """When the witness committed a frame: The first when it was configured,
    and each later one a quarter of a millisecond after the event it answers."""
    if commit == 0:
        return GLASS_WITNESS_START + 5_300_000
    return glass_step_at(commit - 1)[1] + 250_000


def sway_inject_keys():
    """What `dsido wlr inject text hi` wrote on Sway: The action, the keymap
    it uploaded, and four key steps."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, GLASS_INJECT_START,
                "2026-11-27T14:36:53.118240937+00:00")
    c.says_pixel_reading = True
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("inject-wlr")
    c.record("action", m(
        ("action", s("text")), ("text", s("hi")), ("typed", s("hi")), ("skipped", s("")),
        ("key_table", s("US layout, kernel key codes")),
        ("extent", m(("width", u32(1920)), ("height", u32(1080)))),
        ("steps_planned", u64(len(GLASS_STEPS))),
    ), kind=OP, advance=1_000_000, stamps=[c.stamp("requested")])
    c.record("global_bound", m(("interface", s("zwp_virtual_keyboard_manager_v1")),
                               ("version", u32(1))), kind=OP, advance=600_000)
    c.record("keymap", m(
        ("whose", s("uploaded by the instrument to its virtual keyboard, and compiled by the "
                    "compositor")),
        ("layout", s("rules evdev, model pc105, layout us")),
        ("format", m(("raw", u32(1)), ("name", s("xkb_v1")))),
        ("size", u32(len(US_KEYMAP) + 1)), ("text", s(US_KEYMAP)),
    ), advance=900_000)
    for seq, (code, name, state) in enumerate(GLASS_STEPS):
        requested, _ = glass_step_at(seq)
        at(c, requested + 50_000)
        c.record(
            "key",
            m(("seq", u64(seq)), ("key", m(("raw", u32(code)), ("name", s(name)))),
              ("state", s(state)), ("time_ms", u32(requested // 1_000_000 % 2**32))),
            kind=OP, advance=0, correlation={"positional": seq},
            stamps=[c.stamp("requested", requested),
                    c.stamp("time", requested // 1_000_000 % 2**32 * 1_000_000,
                            clock="client_monotonic"),
                    c.stamp("sent")])
    c.end(advance=4_000_000)
    c.write("sway-inject-keys.json", 4_700_000, tool="dsido")


DE_KEYMAP = US_KEYMAP.replace("pc+us+inet(evdev)", "pc+de+inet(evdev)")
DEAD_ON_DE = ("on the layout de it is a dead key (dead_circumflex), which types nothing by "
              "itself, and no sequence of keys is composed for it")


def sway_inject_layout_de():
    """What `dsido wlr inject text 'Zy@^' --layout de` wrote on Sway: The German
    keymap uploaded by its include names, Z with Shift on the key a US keyboard
    has Y on, y on the key it has Z on, the at sign with the right Alt key and
    Q, and the circumflex refused, since it is a dead key there."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 8_600_000_000_000,
                "2026-11-28T15:12:08.440127365+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("inject-wlr")
    # (key code, name, pressed), and the modifier state after a key that changes it.
    strokes = [(42, "leftshift", True, 1), (21, "y", True, None), (21, "y", False, None),
               (42, "leftshift", False, 0), (44, "z", True, None), (44, "z", False, None),
               (100, "rightalt", True, 0x80), (16, "q", True, None), (16, "q", False, None),
               (100, "rightalt", False, 0)]
    c.record("action", m(
        ("action", s("text")), ("text", s("Zy@^")), ("typed", s("Zy@")), ("skipped", s("^")),
        ("key_table", s("de layout, kernel key codes, from the table generated from "
                        "xkeyboard-config's symbols pc+de+inet(evdev)")),
        ("layout", s("de")),
        ("refused", lst([m(("character", s("^")), ("code_point", s("U+005E")),
                           ("reason", s(DEAD_ON_DE)))])),
        ("extent", m(("width", u32(1920)), ("height", u32(1080)))),
        ("steps_planned", u64(len(strokes) + sum(1 for k in strokes if k[3] is not None))),
    ), kind=OP, advance=1_000_000, stamps=[c.stamp("requested")])
    c.record("global_bound", m(("interface", s("zwp_virtual_keyboard_manager_v1")),
                               ("version", u32(1))), kind=OP, advance=600_000)
    c.record("keymap", m(
        ("whose", s("uploaded by the instrument to its virtual keyboard, and compiled by the "
                    "compositor")),
        ("layout", s("rules evdev, model pc105, layout de")),
        ("format", m(("raw", u32(1)), ("name", s("xkb_v1")))),
        ("size", u32(len(DE_KEYMAP) + 1)), ("text", s(DE_KEYMAP)),
    ), advance=900_000)
    seq = 0
    for code, name, pressed, depressed in strokes:
        requested = c.tick(10_000_000)
        time_ms = requested // 1_000_000 % 2**32
        c.record("key", m(("seq", u64(seq)), ("key", m(("raw", u32(code)), ("name", s(name)))),
                          ("state", s("pressed" if pressed else "released")),
                          ("time_ms", u32(time_ms))),
                 kind=OP, advance=50_000, correlation={"positional": seq},
                 stamps=[c.stamp("requested", requested),
                         c.stamp("time", time_ms * 1_000_000, clock="client_monotonic"),
                         c.stamp("sent")])
        seq += 1
        if depressed is not None:
            requested = c.tick(20_000)
            c.record("modifiers", m(("seq", u64(seq)), ("depressed", u32(depressed)),
                                    ("latched", u32(0)), ("locked", u32(0)), ("group", u32(0))),
                     kind=OP, advance=30_000, correlation={"positional": seq},
                     stamps=[c.stamp("requested", requested), c.stamp("sent")])
            seq += 1
    c.end(advance=4_000_000)
    c.write("sway-inject-layout-de.json", 4_900_000, tool="dsido")


KWIN_MACHINE = "9c41e07a5d2b4f86a3e1c7b90d52f648"
KWIN_BOOT = "3e8b1d60-7a4c-4f29-9b15-0c6d2e8f4a71"
NO_WITNESS_FOCUS = ("nothing was sent: --wait-witness waited 20000 ms for a witness window to "
                    "have the keyboard focus, and 1 witness window(s) left a note, and none of "
                    "them has the keyboard focus. Keys sent now would go to whatever has it")


def kwin_witness_unfocused():
    """`dsisee input witness --wait-focus 20s --duration 5` on a desktop that
    never gave the window the keyboard focus, as KWin did not after two portal
    dialogs on 2026-11-28: The note of its focus, the activation it asked for
    without an input serial, the wait that ended with no focus, and no key."""
    start = 9_400_000_000_000
    c = Capture("example-kwin", KWIN_MACHINE, KWIN_BOOT, start,
                "2026-11-28T13:05:44.300118274+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    c.begin("input-witness")
    c.record("window_requested", m(
        ("title", s("dsisee input witness")), ("app_id", s("dsisee-input-witness")),
        ("fullscreen", b(False)), ("output", {"null": None}), ("presentation_feedback", b(True)),
    ), kind="event", advance=1_500_000)
    c.record("presentation_clock", m(("clock_id", u32(1))), kind="event", advance=90_000)
    c.record("configured", m(("first", b(True)), ("width", u32(640)), ("height", u32(360)),
                             ("states", lst([]))), kind="event", advance=3_300_000)
    c.record("focus_announced", m(("announced", b(True))), kind="event", advance=180_000)
    c.record("activation_token_requested", m(
        ("surface", b(True)),
        ("serial", not_read("none was sent: A serial is of an input event, and the window has "
                            "had none")),
    ), kind="event", advance=40_000)
    c.record("activation_requested", m(
        ("token_source", s("a token asked for without an input serial")),
        ("token_length", u64(36)),
    ), kind="event", advance=900_000)
    waited_from = c.now
    c.tick(20_000_000_000)
    c.record("focus_waited", m(("arrived", b(False)), ("limit_ms", u64(20_000))), kind="event",
             advance=0, stamps=[c.stamp("wait_started", waited_from), c.stamp("observed")])
    c.record("focus_awaited", m(("after_ms", u64(3000))), kind="event", advance=3_000_000_000)
    c.record("witness_ended", m(("how", s("duration_elapsed")), ("input_events", u64(0))),
             kind="event", advance=2_000_000_000)
    c.end()
    c.write("kwin-witness-unfocused.json", 38_000_000)
    return start


def kwin_inject_waited(witness_start):
    """`dsido eis inject text hello --wait-witness 20s` beside that witness: The
    wait for a witness with the focus, which ended with none, and nothing sent."""
    c = Capture("example-kwin", KWIN_MACHINE, KWIN_BOOT, witness_start + 1_200_000_000,
                "2026-11-28T13:06:05.781340092+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    c.begin("inject-eis")
    waited_from = c.tick(300_000)
    c.tick(20_000_000_000)
    c.record("witness_wait", m(("focused", b(False)), ("limit_ms", u64(20_000)),
                               ("witnesses", u64(1))),
             advance=0, stamps=[c.stamp("wait_started", waited_from), c.stamp("observed")])
    c.end(status="not_available", detail=NO_WITNESS_FOCUS)
    c.write("kwin-inject-waited.json", 5_100_000, tool="dsido")


# A drag of one finger: Down at 100,200, four motions to 500,100, and up, a
# step every forty milliseconds.
TOUCH_WITNESS_START = 9_600_000_000_000
TOUCH_STEPS = [("touch_down", 100, 200), ("touch_motion", 200, 175), ("touch_motion", 300, 150),
               ("touch_motion", 400, 125), ("touch_motion", 500, 100), ("touch_up", None, None)]
MULTITOUCH = ("multitouch slots (type B): ABS_MT_SLOT, ABS_MT_TRACKING_ID, ABS_MT_POSITION_X "
              "and ABS_MT_POSITION_Y, with BTN_TOUCH and INPUT_PROP_DIRECT")
NO_TOUCH_PROTOCOL = (
    "the wlroots route has no touch protocol: Its two protocols create a virtual keyboard "
    "(virtual-keyboard-unstable-v1) and a virtual pointer (wlr-virtual-pointer-unstable-v1), and "
    "neither has a request that sends a touch. Nothing was opened and nothing was sent. A touch "
    "goes through `dsido eis inject` or `dsido kernel inject`")


def touch_step_at(seq):
    """When a step of the drag was requested, on the clock both captures name."""
    return TOUCH_WITNESS_START + 2_000_000_000 + seq * 40_000_000


SEAT_BITS = [(1, "pointer"), (2, "keyboard"), (4, "touch")]


def seat_said(c, raw, before, advance=60_000, older=False):
    """What a witness's seat said it has. A witness of this build records what
    that is more and less than before, and then each device it asked the seat for
    or gave back (`seat_device`), with when the seat said so and when the request
    was made. One of a build from before 2026-11-28 (`older`) records the
    capabilities alone, and asked for each device once."""
    names = lambda bits: lst([s(name) for bit, name in SEAT_BITS if bits & bit])
    extra = [] if older else [("gained", names(raw & ~before)), ("lost", names(before & ~raw))]
    c.record("seat_capabilities", m(("capabilities", bitmask(raw, SEAT_BITS)), *extra),
             kind="event", advance=advance)
    if older:
        return
    said = c.now
    for bit, name in SEAT_BITS:
        change = "bound" if raw & bit and not before & bit else (
            "released" if before & bit and not raw & bit else None)
        if change is None:
            continue
        request = f"wl_seat.get_{name}" if change == "bound" else f"wl_{name}.release"
        c.tick(9_000)
        c.records.append({
            "mechanism_id": "input-witness",
            "finding_prefix": DISSECTORS["input-witness"][0],
            "member": "seat_device", "kind": "event",
            "stamps": [c.stamp("observed", said), c.stamp("requested")],
            "instrument_arrival_ns": said,
            "batch_ref": None, "correlation": None, "resource": None,
            "payload": m(("device", s(name)), ("change", s(change)), ("request", s(request))),
        })


def sway_witness_touch():
    """`dsisee input witness --duration 5` while a finger was dragged across its
    window through the kernel route: The seat with no touch device, the device of
    `sway-inject-touch.json` appearing and the witness asking for `wl_touch` then,
    each `wl_touch` event with the id the compositor gave the contact, the frame
    after each, the shape and orientation it sent for the contact once, and the
    seat losing the capability when the device was removed, with the witness
    giving the object back. Written by this script and taken on no desktop."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, TOUCH_WITNESS_START,
                "2026-11-28T18:02:10.330118204+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("input-witness")
    c.record("window_requested", m(
        ("title", s("dsisee input witness")), ("app_id", s("dsisee-input-witness")),
        ("fullscreen", b(True)), ("output", {"null": None}), ("presentation_feedback", b(True)),
    ), kind="event", advance=1_500_000)
    c.record("presentation_clock", m(("clock_id", u32(1))), kind="event", advance=90_000)
    seat_said(c, 3, 0)
    window_configured(c)
    # The injector's device was there 1.2415 s after this capture began.
    at(c, TOUCH_WITNESS_START + 1_296_000_000)
    seat_said(c, 7, 3)
    for seq, (member, x, y) in enumerate(TOUCH_STEPS):
        at(c, touch_step_at(seq) + 3_200_000)
        time_ms = c.now // 1_000_000 % 2**32
        fields = [("event", u64(seq))]
        if member != "touch_motion":
            fields.append(("serial", u32(4100 + seq)))
        fields.append(("id", i32(0)))
        if x is not None:
            fields += [("x", f64(float(x))), ("y", f64(float(y)))]
        fields.append(("time_ms", u32(time_ms)))
        c.record(member, m(*fields), kind="event", advance=0,
                 stamps=[c.stamp("time", time_ms * 1_000_000, clock="compositor_monotonic"),
                         c.stamp("observed")])
        if seq == 0:
            c.record("touch_shape", m(("id", i32(0)), ("major", f64(9.0)), ("minor", f64(7.5))),
                     kind="event", advance=8_000)
            c.record("touch_orientation", m(("id", i32(0)), ("orientation", f64(0.0))),
                     kind="event", advance=4_000)
        c.record("touch_frame", m(), kind="event", advance=6_000)
    # The device was removed a quarter of a second after its last event.
    at(c, TOUCH_WITNESS_START + 2_466_000_000)
    seat_said(c, 3, 7)
    c.record("witness_ended", m(("how", s("duration_elapsed")),
                                ("input_events", u64(len(TOUCH_STEPS)))),
             kind="event", advance=2_530_000_000)
    c.end()
    c.write("sway-witness-touch.json", 21_000_000)


def sway_witness_touch_before():
    """The witness of the run of 2026-11-28 on Sway 1.9, in the form the build of
    that day wrote: `dsisee input witness --duration 5` beside a tap through the
    kernel route and then the drag of `sway-inject-touch.json`. The seat gains
    the touch capability with the tap's device, the tap is seen, the seat loses
    the capability with the device, and gains it again with the drag's device.
    That build asked for `wl_touch` once and kept the object, so nothing of the
    drag reached it. It records no `seat_device` and no `gained` or `lost`.
    Written by this script from that run's account, not copied from its
    capture."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, TOUCH_WITNESS_START,
                "2026-11-28T18:02:10.330118204+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("input-witness")
    c.record("window_requested", m(
        ("title", s("dsisee input witness")), ("app_id", s("dsisee-input-witness")),
        ("fullscreen", b(True)), ("output", {"null": None}), ("presentation_feedback", b(True)),
    ), kind="event", advance=1_500_000)
    c.record("presentation_clock", m(("clock_id", u32(1))), kind="event", advance=90_000)
    seat_said(c, 3, 0, older=True)
    window_configured(c)
    # The tap's device, its two events, and the device going.
    at(c, TOUCH_WITNESS_START + 200_000_000)
    seat_said(c, 7, 3, older=True)
    for number, member in enumerate(("touch_down", "touch_up")):
        at(c, TOUCH_WITNESS_START + 740_000_000 + number * 30_000_000)
        time_ms = c.now // 1_000_000 % 2**32
        c.record(member, m(("event", u64(number)), ("serial", u32(4090 + number)),
                           ("id", i32(0)),
                           *([("x", f64(640.0)), ("y", f64(400.0))] if number == 0 else []),
                           ("time_ms", u32(time_ms))),
                 kind="event", advance=0,
                 stamps=[c.stamp("time", time_ms * 1_000_000, clock="compositor_monotonic"),
                         c.stamp("observed")])
        c.record("touch_frame", m(), kind="event", advance=6_000)
    at(c, TOUCH_WITNESS_START + 900_000_000)
    seat_said(c, 3, 7, older=True)
    # The drag's device: The capability comes again, and no event after it.
    at(c, TOUCH_WITNESS_START + 1_296_000_000)
    seat_said(c, 7, 3, older=True)
    at(c, TOUCH_WITNESS_START + 2_466_000_000)
    seat_said(c, 3, 7, older=True)
    c.record("witness_ended", m(("how", s("duration_elapsed")), ("input_events", u64(2))),
             kind="event", advance=2_530_000_000)
    c.end()
    c.write("sway-witness-touch-before.json", 21_000_000)


def sway_inject_touch():
    """What `dsido kernel inject touch drag --at 100,200 --to 500,100 --steps 4`
    writes beside that witness, with `--steps 4 --step-ms 40 --settle-ms 750`: The
    action, the helper and who it ran as, the multitouch device it made with the
    axes it has, the six steps, and the end of the device with when its first and
    last event were written and when it was let go. Written by this script and
    taken on no desktop."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, TOUCH_WITNESS_START + 1_200_000_000,
                "2026-11-28T18:02:11.530402118+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("inject-kernel")
    c.record("action", m(
        ("action", s("touch")), ("gesture", s("drag")), ("touch_id", u32(0)),
        ("x", u32(100)), ("y", u32(200)), ("to_x", u32(500)), ("to_y", u32(100)),
        ("motions", u32(4)), ("step_ms", u64(40)),
        ("extent", m(("width", u32(1920)), ("height", u32(1080)))),
        ("steps_planned", u64(len(TOUCH_STEPS))),
    ), kind=OP, advance=1_000_000, stamps=[c.stamp("requested")])
    c.record("helper_started", m(("helper", s("dsido-uinput")), ("started_with", s("sudo")),
                                 ("settle_ms", u64(750)), ("settle_after_ms", u64(250))),
             kind=OP, advance=200_000, stamps=[c.stamp("requested")])
    c.record("privilege", m(
        ("real_uid", u32(0)), ("effective_uid", u32(0)), ("real_gid", u32(0)),
        ("effective_gid", u32(0)), ("node", s("/dev/uinput")), ("node_present", b(True)),
        ("node_mode", s("0600")), ("node_uid", u32(0)), ("node_gid", u32(0)),
    ), advance=38_000_000)
    asked = c.tick(400_000)
    c.record("device_created", m(
        ("name", s("dsido virtual input")),
        ("syspath", s("/sys/devices/virtual/input/input31")),
        ("devnode", s("/dev/input/event19")),
        ("capabilities", lst([s(MULTITOUCH)])),
        ("axes", lst([
            m(("name", s(name)), ("minimum", i32(0)), ("maximum", i32(most)),
              ("resolution_per_mm", i32(resolution)))
            for name, most, resolution in (
                ("ABS_MT_SLOT", 9, 0), ("ABS_MT_TRACKING_ID", 65535, 0),
                ("ABS_MT_POSITION_X", 1919, 4), ("ABS_MT_POSITION_Y", 1079, 4))
        ])),
    ), kind=OP, advance=1_900_000, stamps=[c.stamp("requested", asked), c.stamp("created")])
    written = []
    for seq, (member, x, y) in enumerate(TOUCH_STEPS):
        requested = touch_step_at(seq)
        at(c, requested + 60_000)
        fields = [("seq", u64(seq)), ("touch_id", u32(0))]
        if x is not None:
            fields += [("x", u32(x)), ("y", u32(y)), ("x_extent", u32(1920)),
                       ("y_extent", u32(1080))]
        fields.append(("written_by", s("the helper, to the uinput device")))
        c.record(member, m(*fields), kind=OP, advance=0, correlation={"positional": seq},
                 stamps=[c.stamp("requested", requested), c.stamp("sent")])
        written.append(c.now)
    let_go = c.tick(250_100_000)
    c.record("device_destroyed", m(
        ("frames_written", u64(len(written))),
        ("kept_after_last_event_ns", u64(let_go - written[-1])),
    ), kind=OP, advance=300_000, stamps=[
        c.stamp("first_event", written[0]), c.stamp("last_event", written[-1]),
        c.stamp("destroy_requested", let_go), c.stamp("destroyed")])
    c.end(advance=2_000_000)
    c.write("sway-inject-touch.json", 6_200_000, tool="dsido")


def sway_inject_touch_wlr():
    """`dsido wlr inject touch tap --at 640,400`: The route has no touch protocol,
    so the action is on record, nothing was opened, and the injector is listed as
    not available."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, TOUCH_WITNESS_START + 9_000_000_000,
                "2026-11-28T18:02:19.330127745+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("inject-wlr")
    c.record("action", m(
        ("action", s("touch")), ("gesture", s("tap")), ("touch_id", u32(0)),
        ("x", u32(640)), ("y", u32(400)),
        ("extent", m(("width", u32(1920)), ("height", u32(1080)))),
        ("steps_planned", u64(2)),
    ), kind=OP, advance=300_000, stamps=[c.stamp("requested")])
    c.end(status="not_available", detail=NO_TOUCH_PROTOCOL)
    c.write("sway-inject-touch-wlr.json", 2_100_000, tool="dsido")


def sway_witness_markers():
    """What `dsisee input witness --markers` wrote on Sway while the injection
    of the fixture above ran: The window with the focus, the four key events,
    and for each a commit whose frame carries the next marker, with its frame
    callback and its presentation feedback."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, GLASS_WITNESS_START,
                "2026-11-27T14:37:10.402771658+00:00")
    c.says_pixel_reading = True
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("input-witness")
    window_opening(c, "dsisee input witness", "dsisee-input-witness", "witness", "marker")
    c.record("seat_capabilities", m(("capabilities", bitmask(
        3, [(1, "pointer"), (2, "keyboard"), (4, "touch")]))), kind="event", advance=60_000)
    window_configured(c)

    def commit(number, after_event):
        requested = glass_commit_at(number)
        at(c, requested)
        c.record("commit", m(
            ("commit", u64(number)),
            ("after_event", {"null": None} if after_event is None else u64(after_event)),
            ("marker", u64(number)),
        ), kind=OP, advance=0, stamps=[c.stamp("requested")])
        return requested

    first = commit(0, None)
    c.record("surface_enter", m(("output_global", u32(42))), kind="event", advance=700_000)
    frame_told(c, 0, first, 9_100_000, 10_600_000, 11_300_000)
    c.record("keyboard_enter", m(("serial", u32(1907)), ("keys_down", u64(0))), kind="event",
             advance=1_800_000)
    c.record("keymap", m(("format", u32(1)), ("size", u32(64_212)),
                         ("fd", {"opaque_res": {"kind": "snapshotable", "meta": []}})),
             kind="event", advance=20_000)
    c.record("modifiers", m(("serial", u32(1908)), ("depressed", u32(0)), ("latched", u32(0)),
                            ("locked", u32(0)), ("group", u32(0))), kind="event", advance=10_000)
    for seq, (code, _, state) in enumerate(GLASS_STEPS):
        _, arrived = glass_step_at(seq)
        time_ms = (arrived - 400_000) // 1_000_000 % 2**32
        at(c, arrived)
        c.record("key", m(
            ("event", u64(seq)), ("serial", u32(1910 + seq)), ("key", u32(code)),
            ("state", s(state)), ("time_ms", u32(time_ms)),
        ), kind="event", advance=0, stamps=[
            c.stamp("time", time_ms * 1_000_000, clock="compositor_monotonic"),
            c.stamp("observed"),
        ])
        requested = commit(seq + 1, seq)
        frame_told(c, seq + 1, requested, 9_100_000, 10_600_000, 11_300_000)
    c.record("witness_ended", m(("how", s("duration_elapsed")),
                                ("input_events", u64(len(GLASS_STEPS)))),
             kind="event", advance=16_900_000_000)
    c.end()
    c.write("sway-witness-markers.json", 13_600_000)


def sway_capture_witness_markers():
    """What `dsisee capture probe --read-markers` wrote on Sway while the
    witness of the fixture above was open: The frame the window showed when it
    was first captured, and one for each frame it committed in answer to a
    key."""
    start = GLASS_WITNESS_START + 1_000_000_000
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, start,
                "2026-11-27T14:37:02.776309120+00:00")
    c.says_pixel_reading = True
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    frames = [(start + 19_000_000, start + 16_200_000, ("decoded", 0, "witness"))]
    for number in range(1, len(GLASS_STEPS) + 1):
        requested = glass_commit_at(number)
        frames.append((requested + 13_000_000 + number * 100_000, requested + 10_600_000,
                       ("decoded", number, "witness")))
    marked_screencopy(c, frames)
    c.write("sway-capture-witness-markers.json", 18_400_000)

# ── Virtual monitors and restore tokens ─────────────────────────────────────

# One GNOME session, two runs of `dsisee capture observe --route portal
# --session remote-desktop --source-types virtual --persist permanent
# --restore-token <file>`: The first through the dialog, which is answered
# with a token, and the second with that token sent.
HOST_MACHINE = "e4a6c8f0b2d14e3795a7c9e1b3d5f708"
HOST_BOOT = "1f3a5c7e-9b0d-4e2f-8a6c-4e6f8a0b2c4d"
FIRST_TOKEN = (36, "9d4e1c7a3f6b8025e1d47a9c3b5f6082a4c6e8f01b3d5f7092a4b6c8d0e2f416")
SECOND_TOKEN = (36, "2b7f0a4c9e1d3586f0a2c4e6b8d0f1357a9c1e3b5d7f9a0c2e4b6d8f0a1c3e57")

HOST_PHASES = [("connect_portal", False, 3_300_000),
               ("read_available_source_types", False, 900_000),
               ("connect_remote_desktop", False, 2_100_000),
               ("create_session", False, 5_600_000), ("select_devices", False, 2_400_000),
               ("select_sources", False, 2_700_000), ("start", True, None),
               ("open_pipewire_remote", False, 1_500_000)]


def virtual_stream(node_id, size, mapping_id, serial):
    return (node_id, [
        ("id", s("0")),
        ("size", m(("width", i32(size[0])), ("height", i32(size[1])))),
        ("source_type", bitmask(4, SOURCE_TYPES)),
        ("mapping_id", s(mapping_id)),
        ("pipewire_serial", u64(serial)),
    ])


def session_host(name, start_ns, timestamp, start_length, persist, issued, node, output_global,
                 cpu_ns):
    """A remote desktop session that asked for a virtual monitor, as a build
    without a PipeWire client records it: The session, the stream not read,
    and the wl_output that appeared for it and went when it was closed."""
    c = Capture("example-gnome-5", HOST_MACHINE, HOST_BOOT, start_ns, timestamp)
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    c.begin("portal-screencast")
    c.record("output_watch", m(
        ("interface", s("wl_output")),
        ("outputs", lst([m(("global", u32(42)), ("name", s("Virtual-1")))])),
    ), advance=2_400_000)
    phases = [(phase, waits, start_length if length is None else length)
              for phase, waits, length in HOST_PHASES]
    cast_session(c, phases, 5, 4, 2, [virtual_stream(node, (1920, 1080), "virt-0", 6000 + node)],
                 session="remote_desktop", persist=persist, issued=issued, available=7)
    answered = next(r["stamps"][1]["value_ns"] for r in c.records
                    if r["member"] == "portal_start")
    c.record("pipewire_stream", m(("node_id", u32(node)), ("buffers", not_read(NO_CLIENT))),
             advance=20_000, resource={"kind": "stream", "id": node, "phase": "updated"})
    output = {"kind": "output", "id": output_global, "phase": "created"}
    at(c, answered + 18_400_000)
    c.record("output_appeared", m(("global", u32(output_global)), ("interface", s("wl_output")),
                                  ("version", u32(4))), kind="event", advance=0, resource=output)
    c.record("output_described", m(
        ("global", u32(output_global)), ("name", s("Meta-0")),
        ("description", s("Virtual remote monitor")), ("width", i32(1920)),
        ("height", i32(1080)), ("refresh", i32(60_000)), ("scale", i32(1)),
    ), kind="event", advance=1_100_000, resource=dict(output, phase="updated"))
    # The session is held open for the two seconds the command was given.
    c.tick(2_000_000_000)
    closed = c.tick(3_900_000)
    c.record("output_removed", m(("global", u32(output_global)),
                                 ("was_there_at_start", b(False)), ("name", s("Meta-0"))),
             kind="event", advance=24_600_000, resource=dict(output, phase="removed"))
    c.record("output_watch_end", m(
        ("appeared", lst([m(("global", u32(output_global)), ("name", s("Meta-0")))])),
        ("removed", lst([m(("global", u32(output_global)), ("name", s("Meta-0")))])),
        ("remaining", lst([])),
        ("session_closed", b(True)),
        ("waited_after_close_ms", u64(24)),
        ("removal_wait_ms", u64(3_000)),
    ), advance=300_000, stamps=[c.stamp("session_closed", closed),
                                c.stamp("observed", c.now + 300_000)])
    c.end()
    c.write(name, cpu_ns)


def gnome_virtual_monitor():
    """The first run: No token to send, the dialog answered after 6.2 s, and
    a token issued and stored."""
    session_host("gnome-virtual-monitor.json", 8_420_000_000_000,
                 "2026-11-28T09:14:02.310447911+00:00", 6_240_000_000, (2, None), FIRST_TOKEN,
                 104, 71, 14_900_000)


def gnome_virtual_monitor_restored():
    """The second run, in the same session: The first run's token sent, Start
    answered after 212 ms, and a new token issued in its place."""
    session_host("gnome-virtual-monitor-restored.json", 8_480_000_000_000,
                 "2026-11-28T09:15:02.417930226+00:00", 212_000_000, (2, FIRST_TOKEN),
                 SECOND_TOKEN, 109, 73, 13_200_000)


# ── Output changes on GNOME and on KWin ─────────────────────────────────────

MUTTER_MODES = [("1920x1080@60.000", 1920, 1080, 60.0, [1.0, 1.25, 1.5, 2.0]),
                ("1280x800@74.994", 1280, 800, 74.99385070800781, [1.0, 1.25, 1.5])]
MUTTER_STATE_SIGNATURE = "(ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv})"
MUTTER_INTERFACE_FILE = ("data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml of GNOME's "
                         "mutter, commit 55982815dc228fe3a885b5cecc8b3a27bea82b79 (2026-11-12), "
                         "fetched 2026-11-28")


def mutter_state(c, serial, current, scale, took=1_050_000):
    """GetCurrentState as the driver records it: The reply's signature and
    the answer raw, one monitor on Virtual-1 with `current` its mode."""
    names = lst([s("Virtual-1"), s("RHT"), s("QEMU Monitor"), s("0x00000000")])
    modes = [lst([s(mode), i32(width), i32(height), f64(refresh), f64(1.0),
                  lst([f64(supported) for supported in scales]),
                  m(*([("is-current", b(True))] if mode == current else []),
                    *([("is-preferred", b(True))] if mode == MUTTER_MODES[1][0] else []))])
             for mode, width, height, refresh, scales in MUTTER_MODES]
    requested = c.now
    c.tick(took)
    c.record("reply", m(("interface", s("org.gnome.Mutter.DisplayConfig")),
                        ("method", s("GetCurrentState")),
                        ("signature", s(MUTTER_STATE_SIGNATURE)), ("read", b(True))), advance=0)
    c.record("current_state", m(
        ("serial", u32(serial)),
        ("monitors", lst([lst([names, lst(modes), m(
            ("color-mode", u32(0)), ("display-name", s("Example Displays 15\"")),
            ("is-builtin", b(False)), ("is-for-lease", b(False)),
            ("supported-color-modes", lst([u32(0)])))])])),
        ("logical_monitors", lst([lst([i32(0), i32(0), f64(scale), u32(0), b(True),
                                       lst([names]), m()])])),
        ("properties", m(("layout-mode", u32(1)), ("supports-changing-layout-mode", b(True)))),
    ), advance=0, stamps=[c.stamp("requested", requested), c.stamp("answered")])
    c.tick(30_000)


def gnome_output_set():
    """What `dsido output set --scale 1.5` wrote on GNOME: The interface held
    against Mutter's own file, the change verified, applied for now, held and
    put back, with each MonitorsChanged."""
    c = Capture("example-gnome-6", "5b9d1f3a7c2e4a680b4d6f8a0c2e4b61",
                "8c0e2a4b-6d1f-4b3a-9e5c-7a9b1d3f5e70", 8_600_000_000_000,
                "2026-11-28T09:17:02.118264305+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    c.begin("set-mutter-display-config")
    c.record("service", m(
        ("bus_name", s("org.gnome.Mutter.DisplayConfig")), ("has_owner", b(True)),
        ("owner", s(":1.28")), ("interface", s("org.gnome.Mutter.DisplayConfig")),
        ("method", s("GetCurrentState"))), advance=700_000)
    declared = lambda signature: m(("declared", s(signature)), ("expected", s(signature)))
    c.record("interface_described", m(
        ("interface", s("org.gnome.Mutter.DisplayConfig")),
        ("get_current_state_out", declared(MUTTER_STATE_SIGNATURE[1:-1])),
        ("apply_monitors_config_in", declared("uua(iiduba(ssa{sv}))a{sv}")),
        ("monitors_changed_signal", b(True)), ("as_expected", b(True)),
        ("expected_from", s(MUTTER_INTERFACE_FILE))), advance=1_300_000)
    c.record("apply_allowed", m(("property", s("ApplyMonitorsConfigAllowed")),
                                ("value", b(True))), advance=600_000)
    current = MUTTER_MODES[1]
    mutter_state(c, 4, current[0], 1.0)
    mode = m(("mode", u64(1)), ("width", i32(current[1])), ("height", i32(current[2])),
             ("refresh", i32(74_994)))

    def state(member, scale, restored=None):
        pairs = [("monitor", u64(0)), ("name", s("Virtual-1")), ("enabled", b(True)),
                 ("mode", mode), ("scale", f64(scale)), ("transform", TRANSFORM_NORMAL),
                 ("position", m(("x", i32(0)), ("y", i32(0))))]
        if restored is not None:
            pairs.append(("restored", b(restored)))
        c.record(member, m(*pairs))

    def logical(scale):
        return lst([m(("x", i32(0)), ("y", i32(0)), ("scale", f64(scale)), ("transform", u32(0)),
                      ("primary", b(True)),
                      ("monitors", lst([m(("connector", s("Virtual-1")),
                                          ("mode", s(current[0])))])))])

    methods = {0: "verify", 1: "temporary"}

    def configure(number, member, purpose, serial, method, scale, answer_after, changed=None):
        c.tick(20_000)
        requested = c.now
        c.record(member, m(("configuration", u64(number)), ("purpose", s(purpose)),
                           ("serial", u32(serial)), ("method", enumerated(method, methods[method])),
                           ("logical_monitors", logical(scale))),
                 kind=OP, advance=0, correlation={"positional": number},
                 stamps=[c.stamp("requested", requested)])
        events = [(answer_after, "configuration.returned",
                   m(("configuration", u64(number))), {"positional": number})]
        if changed is not None:
            events.append((changed, "monitors_changed", m(("signal", s("MonitorsChanged")),
                                                          ("body_signature", s(""))), None))
        for after, event_member, payload, correlation in sorted(events, key=lambda e: e[0]):
            c.now = requested + after
            stamps = [c.stamp("observed")]
            if correlation is not None:
                stamps.append(c.stamp("requested", requested))
            c.record(event_member, payload, kind="event", advance=0, correlation=correlation,
                     stamps=stamps)

    c.record("action", m(
        ("action", s("set_output")), ("output", s("Virtual-1")), ("monitor", u64(0)),
        ("set", m(("scale", f64(1.5)))), ("test_only", b(False)),
        ("apply_method", enumerated(1, "temporary")), ("hold_ms", u64(5_000)),
    ), kind=OP, stamps=[c.stamp("requested")])
    state("state_before", 1.0)
    configure(0, "test", "test", 4, 0, 1.5, 2_300_000)
    configure(1, "apply", "apply", 4, 1, 1.5, 41_800_000, changed=38_200_000)
    c.tick(5_000_000_000)
    mutter_state(c, 5, current[0], 1.5)
    configure(2, "apply", "restore", 5, 1, 1.0, 39_500_000, changed=36_900_000)
    mutter_state(c, 6, current[0], 1.0)
    state("state_after", 1.0, restored=True)
    c.end()
    c.write("gnome-output-set.json", 6_800_000, tool="dsido")


NO_KDE_TEST = ("kde_output_configuration_v2 has no request that tests a configuration, so the "
               "change is applied without one")


def kde_output_set():
    """What `dsido output set --scale 1.25` wrote on KWin 6.8.2: The devices
    read through the registry, the change applied untested, held and put
    back, with the device events KWin sent before each answer."""
    c = Capture("example-plasma-new", "7d15b3f08c2a4e69a1d4f6c8e0b29a37",
                "c92a4e16-8d3b-47f5-a0c6-5e7f9b1d3a48", 912_400_000_000,
                "2026-11-28T10:02:41.550318207+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    device, first_mode = 4278190080, 4278190081
    resource = {"kind": "output", "id": device, "phase": "updated"}
    c.begin("set-kde-output")
    for interface, version in (("kde_output_management_v2", 22),
                               ("kde_output_device_registry_v2", 26)):
        c.record("global_bound", m(("interface", s(interface)), ("version", u32(version)),
                                   ("advertised_version", u32(version)),
                                   ("global", u32(global_of(KWIN_6_8_GLOBALS, interface)))))
    c.record("registry.output", m(("device", u32(device))), kind="event", advance=3_000,
             resource=dict(resource, phase="created"))
    event = lambda member, *pairs: c.record(member, m(("device", u32(device)), *pairs),
                                            kind="event", advance=3_000, resource=resource)
    event("device.geometry", ("x", i32(0)), ("y", i32(0)), ("physical_width", i32(340)),
          ("physical_height", i32(210)), ("subpixel", m(("raw", u32(0)), ("name", s("unknown")))),
          ("make", s("Example Displays")), ("model", s("Panel 15")),
          ("transform", TRANSFORM_NORMAL))
    event("device.scale", ("factor", f64(1.0)))
    event("device.name", ("name", s("Virtual-1")))
    for place, (width, height, refresh) in enumerate(KDE_MODES):
        mode = first_mode + place
        event("device.mode", ("mode", u64(mode)))
        c.record("mode.size", m(("mode", u64(mode)), ("device", u32(device)),
                                ("width", i32(width)), ("height", i32(height))),
                 kind="event", advance=3_000, resource=resource)
        c.record("mode.refresh", m(("mode", u64(mode)), ("device", u32(device)),
                                   ("refresh", i32(refresh))),
                 kind="event", advance=3_000, resource=resource)
    event("device.current_mode", ("mode", u64(first_mode)))
    event("device.enabled", ("enabled", i32(1)))
    event("device.done")
    mode = m(("mode", u64(first_mode)), ("width", i32(1280)), ("height", i32(800)),
             ("refresh", i32(74_994)))

    def state(member, scale, restored=None):
        pairs = [("device", u64(device)), ("name", s("Virtual-1")), ("enabled", b(True)),
                 ("mode", mode), ("scale", f64(scale)), ("transform", TRANSFORM_NORMAL),
                 ("position", m(("x", i32(0)), ("y", i32(0))))]
        if restored is not None:
            pairs.append(("restored", b(restored)))
        c.record(member, m(*pairs))

    def configure(number, purpose, set_, scale, answer_after):
        c.tick(20_000)
        requested = c.now
        c.tick(32_000)
        c.record("apply", m(("configuration", u64(number)), ("purpose", s(purpose)),
                            ("device", u64(device)), ("set", set_)),
                 kind=OP, advance=0, correlation={"positional": number},
                 stamps=[c.stamp("requested", requested), c.stamp("sent")])
        # The device's new state comes before the answer.
        c.now = requested + answer_after - 900_000
        event("device.scale", ("factor", f64(scale)))
        event("device.done")
        c.now = requested + answer_after
        c.record("configuration.applied", m(("configuration", u64(number))), kind="event",
                 advance=0, correlation={"positional": number})

    c.record("action", m(
        ("action", s("set_output")), ("output", s("Virtual-1")), ("device", u64(device)),
        ("set", m(("scale", f64(1.25)))), ("test_only", b(False)),
        ("tested", not_read(NO_KDE_TEST)), ("hold_ms", u64(3_000)),
    ), kind=OP, stamps=[c.stamp("requested")])
    state("state_before", 1.0)
    configure(0, "apply", m(("scale", f64(1.25))), 1.25, 27_400_000)
    c.tick(3_000_000_000)
    before = m(("mode", mode), ("scale", f64(1.0)), ("transform", TRANSFORM_NORMAL),
               ("position", m(("x", i32(0)), ("y", i32(0)))))
    configure(1, "restore", before, 1.0, 25_100_000)
    state("state_after", 1.0, restored=True)
    c.end()
    c.write("kde-output-set.json", 5_900_000, tool="dsido")


# ── A window and its cursor through ext-image-copy-capture ─────────────────

COSMIC_HOST = "example-cosmic"
COSMIC_MACHINE = "3b9e0d417c5a4f62b1d08e6a9f2c7d15"
COSMIC_BOOT = "7a1d3c9e-5b20-4f68-9c1a-2e4d6f8a0b13"
# The counter of the first frame the capture of the window shows: The
# animation had been running for five seconds when the capture began.
WINDOW_FIRST_COUNTER = 300


def cosmic_window_capture():
    """`dsisee capture probe --window --cursor` on a compositor with the foreign
    toplevel list: Three windows listed, the animation's captured, and the cursor's
    own session over it, with the cursor moving on and off the window. Each frame
    of the cursor is followed by the hash of its bytes."""
    c = Capture(COSMIC_HOST, COSMIC_MACHINE, COSMIC_BOOT, 6_200_000_000_000,
                "2026-11-28T11:40:17.220918334+00:00")
    shown = []
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    c.says_pixel_reading = True
    c.begin("ext-image-copy")
    windows = [("org.example.Editor", "notes.txt", "4f1a9c2e"),
               ("dsido-screen-animate", "dsido screen animate", "8d03b7f1"),
               ("org.example.Terminal", "tester@example-cosmic: ~", "c2e65a90")]
    for index in range(len(windows)):
        c.record("toplevel", m(), kind="event", advance=400_000 if index == 0 else 2_000,
                 resource={"kind": "toplevel", "id": index, "phase": "created"})
    for index, (app_id, title, identifier) in enumerate(windows):
        about = {"resource": {"kind": "toplevel", "id": index, "phase": "updated"}}
        c.record("toplevel.identifier", m(("identifier", s(identifier))), kind="event",
                 advance=300_000 if index == 0 else 2_000, **about)
        c.record("toplevel.title", m(("title", s(title))), kind="event", advance=1_000, **about)
        c.record("toplevel.app_id", m(("app_id", s(app_id))), kind="event", advance=1_000, **about)
        c.record("toplevel.done", m(), kind="event", advance=1_000, **about)
    c.record("create_source", m(
        ("source", s("toplevel")), ("toplevel", u64(1)), ("asked_for", s("dsido-screen-animate")),
        ("title", s("dsido screen animate")), ("app_id", s("dsido-screen-animate")),
        ("identifier", s("8d03b7f1")),
    ), kind=OP, advance=60_000)
    c.records[-1]["stamps"] = [c.stamp("requested")]

    def constraints(prefix, session_id, width, height, shm):
        about = {"correlation": {"id": session_id}}
        res = {"kind": "session", "id": session_id, "phase": "updated"}
        c.record(prefix + "buffer_size", m(("width", u32(width)), ("height", u32(height))),
                 kind="event", advance=320_000, resource=res, **about)
        c.record(prefix + "shm_format", m(("format", s(shm))), kind="event", advance=1_000,
                 resource=res, **about)
        c.record(prefix + "done", m(), kind="event", advance=1_000,
                 resource={"kind": "session", "id": session_id, "phase": "created"}, **about)

    # A capture of a build that says what its buffers are: The kind and the
    # size on each buffer, and the kind on each request. The fixtures of
    # ext_image_copy() above are of a build before it.
    def create_buffer(prefix, width, height, shm):
        c.record(prefix + "create_buffer", m(
            ("buffer_kind", s("shm")),
            ("width", u32(width)), ("height", u32(height)), ("stride", u32(width * 4)),
            ("format", s(shm)), ("size", u64(width * 4 * height)),
        ), kind=OP, advance=1_900_000)
        c.records[-1]["stamps"] = [c.stamp("requested")]

    def request(prefix, kind, serial, advance):
        c.record(prefix + "capture", m(("buffer_kind", s("shm"))), kind=OP, advance=advance,
                 batch_ref=serial, correlation={"id": serial},
                 resource={"kind": kind, "id": serial, "phase": "created"})
        c.records[-1]["stamps"] = [c.stamp("requested")]

    def ready(prefix, kind, serial, advance, damage):
        about = {"batch_ref": serial, "correlation": {"id": serial},
                 "resource": {"kind": kind, "id": serial, "phase": "updated"}}
        x, y, width, height = damage
        c.record(prefix + "damage", m(("x", i32(x)), ("y", i32(y)), ("width", i32(width)),
                                      ("height", i32(height))), kind="event", advance=advance,
                 **about)
        c.record(prefix + "ready", m(), kind="event", advance=3_000, **about)

    def cursor_event(member, at=None, advance=900_000):
        pairs = [] if at is None else [("x", i32(at[0])), ("y", i32(at[1]))]
        c.record("cursor." + member, m(*pairs), kind="event", advance=advance,
                 correlation={"id": 1})

    constraints("", 0, 640, 360, "Xrgb8888")
    c.record("create_cursor_session", m(), kind=OP, advance=40_000)
    c.records[-1]["stamps"] = [c.stamp("requested")]
    constraints("cursor.", 1, 24, 24, "Argb8888")
    c.record("pixel_reading", m(
        ("on", b(True)), ("looks_for", s("a screen marker in each buffer")),
        ("keeps", s("the counter decoded, the emitter, where the marker was found and a "
                    "confidence; no pixel")),
        ("memory", s(OWN_POOL)),
    ), kind=OP, advance=30_000, stamps=[c.stamp("observed")])
    create_buffer("", 640, 360, "Xrgb8888")
    create_buffer("cursor.", 24, 24, "Argb8888")
    # The compositor answers every request for a frame of the cursor at once,
    # with the image as it is, as cosmic-comp 1.0.0 was seen to on 2026-11-28:
    # Three frames of the cursor for each of the source's, each with the bytes
    # of the frame before until the image changes.
    arrow, text_field = "9a3f5c1e07b2d468", "41c08e7d2b95a6f3"
    cursor_frames = [0]

    def cursor_answered(image):
        serial = cursor_frames[0]
        ready("cursor.", "cursor_frame", serial, 170_000, (0, 0, 24, 24))
        started = c.tick(4_000)
        c.tick(3_000)
        c.record("cursor.image", m(("length", u64(24 * 24 * 4)), ("fnv1a_64", s(image))),
                 kind="derived", advance=0, batch_ref=serial,
                 resource={"kind": "cursor_frame", "id": serial, "phase": "updated"},
                 stamps=[c.stamp("read_started", started), c.stamp("observed")])
        cursor_frames[0] += 1
        request("cursor.", "cursor_frame", serial + 1, 30_000)

    request("cursor.", "cursor_frame", 0, 30_000)
    request("", "frame", 0, 40_000)
    cursor_answered(arrow)
    cursor_event("enter", advance=200_000)
    cursor_event("hotspot", (4, 2), advance=1_000)
    for serial in range(12):
        if serial > 0:
            request("", "frame", serial, 110_000)
        for _ in range(3):
            cursor_answered(arrow)
        ready("", "frame", serial, 15_600_000, (0, 0, 216, 216))
        shown.append((WINDOW_FIRST_COUNTER + serial, c.now))
        marker_read(c, serial, "decoded", counter=WINDOW_FIRST_COUNTER + serial,
                    emitter="animation", copied=640 * 360 * 4, place=(24, 24))
        if serial < 9:
            cursor_event("position", (120 + serial * 14, 80 + serial * 6))
    # The pointer reaches a text field: The next frame of the cursor holds
    # another image.
    cursor_event("hotspot", (11, 11), advance=1_000)
    cursor_answered(text_field)
    cursor_event("leave", advance=2_000_000)
    c.end()
    c.write("cosmic-window-capture.json", 21_700_000)
    return shown


def cosmic_screen_animate(shown):
    """What `dsido screen animate` wrote on that compositor while its window was
    captured: The frames the capture of the window showed, each committed 9 ms
    before the buffer that shows it arrived, five from before the capture began
    and three after it had ended. `shown` is each counter the capture decoded
    with when its buffer arrived."""
    first_counter, first_arrival = shown[0]
    before, after = 5, 3
    committed = {counter: arrived - 9_000_000 for counter, arrived in shown}
    period = (shown[-1][1] - first_arrival) // (len(shown) - 1)
    for n in range(1, before + 1):
        committed[first_counter - n] = committed[first_counter] - n * period
    for n in range(1, after + 1):
        committed[shown[-1][0] + n] = committed[shown[-1][0]] + n * period
    commits = sorted(committed.items())
    c = Capture(COSMIC_HOST, COSMIC_MACHINE, COSMIC_BOOT, commits[0][1] - 40_000_000,
                "2026-11-28T11:40:16.118204771+00:00")
    c.instrument_clock_id = 1
    c.says_pixel_reading = True
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("animate-screen")
    window_opening(c, "dsido screen animate", "dsido-screen-animate", "animation", "marker")
    window_configured(c)
    c.record("action", m(
        ("action", s("animate")), ("rate_hz", u32(60)), ("period_ns", u64(MARKER_PERIOD_NS)),
        ("pattern", s("marker")), ("duration_ms", u64(20_000)),
    ), kind=OP, advance=150_000, stamps=[c.stamp("observed")])
    pending = []
    for counter, requested in commits:
        while pending and pending[0][1] + 11_000_000 <= requested:
            earlier, was_at = pending.pop(0)
            frame_told(c, earlier, was_at, 7_000_000, 8_100_000, 8_600_000)
        at(c, requested)
        c.record("commit", m(("commit", u64(counter)), ("tick", u64(counter)),
                             ("marker", u64(counter))),
                 kind=OP, advance=0,
                 stamps=[c.stamp("deadline", requested - 60_000), c.stamp("requested")])
        pending.append((counter, requested))
    for earlier, was_at in pending:
        frame_told(c, earlier, was_at, 7_000_000, 8_100_000, 8_600_000)
    c.record("animation_ended", m(("how", s("duration_elapsed")), ("commits", u64(len(commits)))),
             kind="event", advance=240_000_000)
    c.end()
    c.write("cosmic-screen-animate.json", 6_400_000, tool="dsido")


GPU_MACHINE = "c2d94b7f61a0483e9b5d7f1a3c5e8024"
GPU_BOOT = "5b1e7c93-0a4d-4e26-b8f1-6d3a9c5e7b40"
# The rows of a marker of 24-pixel cells, at the stride of a 2560-pixel row.
MARKER_ROWS = 168 * 10_240
SYNC_REFUSED = (HELPER_REFUSED + "DMA_BUF_IOCTL_SYNC at the start of the read was refused: "
                "Input/output error (os error 5)")


# What the instrument's records of a DMA-BUF on ext-image-copy-capture say:
# The render node 226:128 of a machine whose graphics device sysfs places at
# one PCI address, and the format the shared-memory route takes.
RENDER_NODE = "/dev/dri/renderD128"
RENDER_DEVICE = (226 << 8) | 128
XR24 = int.from_bytes(b"XR24", "little")
# What a build from 2026-12-04 on says of a DMA-BUF it allocated: Read through
# libgbm's own mapping, which gives linear rows whatever the modifier.
DMABUF_STATEMENT = (
    "a DMA-BUF the instrument allocated through libgbm, read through libgbm's own read-only "
    "mapping (gbm_bo_map), which gives linear rows whatever the buffer's modifier, and copied "
    "out of it")
DMABUF_MEMORY = (
    f"DMA-BUF allocated through libgbm on {RENDER_NODE}, modifier 0x0 (DRM_FORMAT_MOD_LINEAR); "
    "mapped read-only through libgbm (gbm_bo_map) and its rows copied out")
GBM_MAP_PATH = "libgbm map (gbm_bo_map), read-only"
FORMAT_BECAUSE = ("the format the shared-memory route takes, Xrgb8888 (DRM XR24), which the "
                  "session also offers as a DMA-BUF")


def dmabuf_constraints(c, width, height, modifiers):
    """A session's constraints for an output, with a render node and the format
    the shared-memory route takes offered as a DMA-BUF too."""
    session = {"kind": "session", "id": 0, "phase": "updated"}
    about = {"correlation": {"id": 0}, "resource": session}
    c.record("buffer_size", m(("width", u32(width)), ("height", u32(height))), kind="event",
             advance=340_000, **about)
    c.record("shm_format", m(("format", s("Argb8888"))), kind="event", advance=1_000, **about)
    c.record("shm_format", m(("format", s("Xrgb8888"))), kind="event", advance=1_000, **about)
    c.record("dmabuf_device", m(("device", {"bytes": list(RENDER_DEVICE.to_bytes(8, "little"))})),
             kind="event", advance=1_000, **about)
    c.record("dmabuf_format", m(("fourcc", u32(XR24)),
                                ("modifiers", lst([u64(raw) for raw in modifiers]))),
             kind="event", advance=1_000, **about)
    c.record("done", m(), kind="event", advance=1_000, correlation={"id": 0},
             resource={"kind": "session", "id": 0, "phase": "created"})


KEEPS_WITH_ROWS_HELD = (
    "the counter decoded, the emitter, where the marker was found and a confidence; for a "
    "buffer with no marker decoded, figures of what its rows held from which no image can be "
    "rebuilt; no pixel")


def rows_held_only_zero(width, height):
    """A `marker_read`'s `rows_held` for a buffer whose every byte was zero:
    One value, so every row is the first."""
    zero = lst([u32(0)] * 4)
    return m(("rows", u32(height)), ("pixels", u64(width * height)),
             ("all_zero", u64(width * height)), ("color_zero", u64(width * height)),
             ("only_value", zero), ("distinct_values", u32(1)),
             ("byte_min", zero), ("byte_max", zero), ("rows_like_first", u32(height)))


def dmabuf_output_source(c, output_global, output_name):
    out = {"kind": "output", "id": output_global, "phase": "updated"}
    c.record("wl_output.name", m(("name", s(output_name))), kind="event", advance=700_000,
             resource=out)
    c.record("create_source", m(
        ("source", s("output")), ("output_global", u32(output_global)),
        ("output_name", s(output_name)),
    ), kind=OP, advance=90_000)
    c.records[-1]["stamps"] = [c.stamp("requested")]


def cosmic_capture_dmabuf():
    """`dsisee capture probe --buffers dmabuf --read-markers` on cosmic-comp: The
    session names a render node and offers the format the shared-memory route
    takes as a DMA-BUF too. The instrument allocates a linear buffer through
    libgbm and every frame is copied into it and read through libgbm's own
    mapping, which names the stride it gave. The
    compositor damages a part of each frame after the first, which is what it
    gives a client of DMA-BUFs. No marker is found in any buffer, and the
    figures of what the rows held say each held only zero bytes (see
    `rows_held_only_zero`)."""
    c = Capture(COSMIC_HOST, COSMIC_MACHINE, COSMIC_BOOT, 6_400_000_000_000,
                "2026-12-04T15:12:40.118204551+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    c.says_pixel_reading = True
    width, height = 1280, 720
    c.begin("ext-image-copy")
    c.record("pixel_reading", m(
        ("on", b(True)), ("looks_for", s("a screen marker in each buffer")),
        ("keeps", s(KEEPS_WITH_ROWS_HELD)),
        ("memory", s(DMABUF_STATEMENT)),
    ), kind=OP, advance=30_000, stamps=[c.stamp("observed")])
    dmabuf_output_source(c, 41, "eDP-1")
    dmabuf_constraints(c, width, height, [0x0200_0000_0000_0003, 0])
    c.record("create_buffer", m(
        ("buffer_kind", s("dmabuf")),
        ("width", u32(width)), ("height", u32(height)), ("stride", u32(width * 4)),
        ("format", s("Xrgb8888")),
        ("drm_format", m(("fourcc", u32(XR24)), ("code", s("XR24")))),
        ("format_chosen_because", s(FORMAT_BECAUSE)),
        ("modifiers_offered", lst([u64(0x0200_0000_0000_0003), u64(0)])),
        ("modifier", drm_modifier(0)),
        ("planes", lst([m(("plane", u32(0)), ("offset", u32(0)), ("stride", u32(width * 4)))])),
        ("device", u64(RENDER_DEVICE)), ("device_major", u32(226)), ("device_minor", u32(128)),
        ("render_node", s(RENDER_NODE)),
        ("render_node_found", s("its device number, 226:128, is the one the session named")),
        ("gbm_backend", s("drm")),
        ("linux_dmabuf_version", u32(4)),
    ), kind=OP, advance=3_100_000)
    c.records[-1]["stamps"] = [c.stamp("requested")]
    for serial in range(8):
        frame = {"kind": "frame", "id": serial, "phase": "updated"}
        about = {"batch_ref": serial, "correlation": {"id": serial}, "resource": frame}
        c.record("capture", m(("buffer_kind", s("dmabuf"))), kind=OP, advance=110_000,
                 batch_ref=serial, correlation={"id": serial},
                 resource={"kind": "frame", "id": serial, "phase": "created"})
        c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("transform", m(("transform", s("Normal"))), kind="event",
                 advance=14_200_000 + serial * 150_000, **about)
        damage = (0, 0, width, height) if serial == 0 else (96, 64, 216, 216)
        c.record("damage", m(("x", i32(damage[0])), ("y", i32(damage[1])),
                             ("width", i32(damage[2])), ("height", i32(damage[3]))),
                 kind="event", advance=2_000, **about)
        nanos = 220_000_000 + serial * 16_666_667
        c.record("presentation_time", m(
            ("tv_sec_hi", u32(0)), ("tv_sec_lo", u32(6399)), ("tv_nsec", u32(nanos)),
        ), kind="event", advance=2_000, **about,
            stamps=[c.stamp("presentation", 6399 * 1_000_000_000 + nanos,
                            clock="compositor_monotonic")])
        c.record("ready", m(), kind="event", advance=3_000, **about)
        started = c.now + 50_000
        at(c, started + 1_900_000)
        c.record("marker_read", m(
            ("outcome", s("not_found")), ("rows_held", rows_held_only_zero(width, height)),
            ("memory", s(DMABUF_MEMORY)),
            ("read_path", s(GBM_MAP_PATH)), ("map_stride", u32(width * 4)),
            ("pixel_format", s("Xrgb8888")),
            ("bytes_copied", u64(width * 4 * height)),
        ), kind="derived", advance=0, batch_ref=serial, resource=frame,
            stamps=[c.stamp("read_started", started), c.stamp("observed")])
    c.end()
    c.write("cosmic-capture-dmabuf.json", 30_400_000)


def cosmic_capture_dmabuf_refused():
    """The same command where the compositor answered the DMA-BUF's parameters
    with `failed`: No frame was asked for, and the capture ends refused."""
    c = Capture(COSMIC_HOST, COSMIC_MACHINE, COSMIC_BOOT, 6_410_000_000_000,
                "2026-12-04T15:12:51.402715920+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    c.begin("ext-image-copy")
    dmabuf_output_source(c, 41, "eDP-1")
    dmabuf_constraints(c, 1280, 720, [0x0200_0000_0000_0003])
    c.record("linux_dmabuf_params.failed", m(), kind="event", advance=2_600_000)
    reason = ("the compositor answered the buffer's parameters with `failed`: It did not take the "
              "DMA-BUF made to the constraints its session named")
    c.record("buffer_not_made", m(
        ("buffer_kind", s("dmabuf")), ("step", s("compositor")), ("fault_kind", s("refused")),
        ("reason", s(reason)), ("device", u64(RENDER_DEVICE)),
        ("modifiers_offered", lst([u64(0x0200_0000_0000_0003)])),
        ("render_node", s(RENDER_NODE)), ("modifier", u64(0x0200_0000_0000_0003)),
    ), advance=40_000, correlation={"id": 0})
    c.end("refused", reason)
    c.write("cosmic-capture-dmabuf-refused.json", 6_100_000)


# The wall clock's seconds when cosmic-comp 1.0.0 sent a frame with no damage
# the time it completed it, read from SystemTime (measured 2026-12-04).
WALL_CLOCK_S = 1_796_406_660


def cosmic_capture_wall_clock():
    """`dsisee capture probe --route ext-image-copy` on cosmic-comp of a still
    screen: The first frame has damage and a presentation time on the monotonic
    clock. Every later frame has no damage, which the compositor completes at
    once, and carries a time read from the wall clock, which is later than the
    arrival of the record that holds it."""
    c = Capture(COSMIC_HOST, COSMIC_MACHINE, COSMIC_BOOT, 6_420_000_000_000,
                "2026-12-04T15:13:01.553120874+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    width, height = 1280, 720
    c.begin("ext-image-copy")
    dmabuf_output_source(c, 41, "eDP-1")
    session = {"kind": "session", "id": 0, "phase": "updated"}
    about = {"correlation": {"id": 0}, "resource": session}
    c.record("buffer_size", m(("width", u32(width)), ("height", u32(height))), kind="event",
             advance=340_000, **about)
    c.record("shm_format", m(("format", s("Xrgb8888"))), kind="event", advance=1_000, **about)
    c.record("done", m(), kind="event", advance=1_000, correlation={"id": 0},
             resource={"kind": "session", "id": 0, "phase": "created"})
    c.record("create_buffer", m(
        ("buffer_kind", s("shm")),
        ("width", u32(width)), ("height", u32(height)), ("stride", u32(width * 4)),
        ("format", s("Xrgb8888")), ("size", u64(width * 4 * height)),
    ), kind=OP, advance=900_000)
    c.records[-1]["stamps"] = [c.stamp("requested")]
    for serial in range(6):
        frame = {"kind": "frame", "id": serial, "phase": "updated"}
        about = {"batch_ref": serial, "correlation": {"id": serial}, "resource": frame}
        c.record("capture", m(("buffer_kind", s("shm"))), kind=OP, advance=90_000,
                 batch_ref=serial, correlation={"id": serial},
                 resource={"kind": "frame", "id": serial, "phase": "created"})
        c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("transform", m(("transform", s("Normal"))), kind="event",
                 advance=13_300_000 if serial == 0 else 240_000, **about)
        if serial == 0:
            c.record("damage", m(("x", i32(0)), ("y", i32(0)), ("width", i32(width)),
                                 ("height", i32(height))), kind="event", advance=2_000, **about)
            seconds, nanos = divmod(c.now - 2_600_000, 1_000_000_000)
        else:
            seconds, nanos = WALL_CLOCK_S, 841_460_830 + serial * 310_000
        c.record("presentation_time", m(
            ("tv_sec_hi", u32(0)), ("tv_sec_lo", u32(seconds)), ("tv_nsec", u32(nanos)),
        ), kind="event", advance=2_000, **about,
            stamps=[c.stamp("presentation", seconds * 1_000_000_000 + nanos,
                            clock="compositor_monotonic")])
        c.record("ready", m(), kind="event", advance=3_000, **about)
    c.end()
    c.write("cosmic-capture-wall-clock.json", 9_800_000)


def linear_cast(c, buffers, period=16_666_667, refused_at=5):
    """A screen cast on a machine with a GPU, taken with `--modifiers linear
    --read-markers`: Linear DMA-BUFs the client library did not map, read
    through the helper. The first buffer is from before the animation's window
    opened and is copied whole; after a marker was found only its rows are;
    and the driver refused the sync of the buffer `refused_at`, when one is
    named. `buffers` is how many, one every `period`."""
    c.says_pixel_reading = True
    c.instrument_clock_id = 1
    if c.environment is None:
        c.environment = environment("wayland-0", 1000, EVERYTHING)
    c.begin("portal-screencast")
    cast_session(c, CAST_PHASES, 5, 1, 2,
                 [monitor_stream(87, (0, 0), (2560, 1440), "b7e2", 4412)])
    cast_pixel_reading(c, WHERE_MAPPED_OR_HELPED)
    size = (2560, 1440)
    rates = [(60, 1), (1, 1), (60, 1)]
    reads = []
    for index in range(buffers):
        if index == 0:
            reads.append(("not_found", None, 2_950_000, WHOLE_BUFFER, None, HELPER_PATH))
        elif index == 1:
            reads.append(("decoded", 0, 3_020_000, WHOLE_BUFFER, None, HELPER_PATH))
        elif index == refused_at:
            reads.append(("not_read", None, 41_000, 0, SYNC_REFUSED, HELPER_PATH))
        elif refused_at is not None and index == refused_at + 1:
            # Nothing is remembered after a buffer that was not read.
            reads.append(("decoded", index - 1, 3_010_000, WHOLE_BUFFER, None, HELPER_PATH))
        else:
            reads.append(("decoded", index - 1, 420_000, MARKER_ROWS, None, HELPER_PATH))
    base = c.now + 50_000_000
    cast_stream(
        c, 87,
        accepted=[spa_video_format(3, 8, [0], size, (0, 1), [(60, 1), (1, 1), (240, 1)]),
                  spa_video_format(3, 8, None, size, (0, 1), [(60, 1), (1, 1), (240, 1)])],
        offered=[spa_video_format(3, 8, [0x0100000000000002, 0, MOD_INVALID], size, (0, 1),
                                  rates),
                 spa_video_format(3, 8, None, size, (0, 1), rates)],
        chosen=spa_negotiated_format(8, 0, size, (0, 1), rates),
        buffers=[
            (41_300_000 if index == 0 else period - reads[index - 1][2] - 9_000,
             base + index * period,
             spa_buffer(3, 14_745_600, 10_240, 900 + index, base + index * period,
                        damage=[(0, 0, 216, 216)], data_flags=3))
            for index in range(buffers)
        ],
        asked="linear", reads=reads, memory=HELPED_MEMORY)
    c.tick(1_900_000_000)
    c.end()


def sway_screencast_cursor():
    """A screen cast asked for the cursor as metadata, in the shape `dsisee
    capture probe --route portal --cursor-mode metadata` writes it, with the
    pointer moving over what is shared: The cursor's image with the first
    buffer, positions that come in buffers with no frame, another image over
    a text field, and a last buffer whose block names no cursor. Written by
    this script and taken on no desktop. What comes back is when the buffer
    with the first new position arrived, for the injection that goes with it."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 6_600_000_000_000,
                "2026-11-28T17:20:31.447102885+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("portal-screencast")
    cast_session(c, CAST_PHASES, 5, 1, 4,
                 [monitor_stream(71, (0, 0), (1920, 1080), "DP-1", 3120)])
    size = (1920, 1080)
    rates = [(60, 1), (1, 1), (60, 1)]
    whole = 8_294_400
    cursors = [
        (whole, dict(at=(600, 400), image=("arrow", 61_000))),
        (whole, dict(at=(600, 400))),
        (0, dict(at=(640, 400))),
        (0, dict(at=(660, 400))),
        (whole, dict(at=(680, 400))),
        (0, dict(at=(700, 400), hotspot=(12, 12), image=("text", 58_000))),
        (whole, dict(named=False)),
    ]
    base = 6_604_300_000_000
    first = len(c.records)
    cast_stream(
        c, 71,
        accepted=[spa_video_format(3, 8, None, size, (0, 1), [(60, 1), (1, 1), (240, 1)])],
        offered=[spa_video_format(3, 8, None, size, (0, 1), rates)],
        chosen=spa_negotiated_format(8, None, size, (0, 1), rates),
        buffers=[
            (52_100_000 if index == 0 else 8_000_000 * (3 if index == 2 else 1),
             base + index * 8_000_000,
             spa_buffer(2, bytes_, 7_680, 300 + index, base + index * 8_000_000,
                        damage=[(0, 0, 1920, 1080)] if bytes_ else None,
                        cursor=cursor, fd=27, data_flags=9))
            for index, (bytes_, cursor) in enumerate(cursors)
        ])
    moved_at = [r for r in c.records[first:] if r["member"] == "buffer"][2]["instrument_arrival_ns"]
    c.tick(1_400_000_000)
    c.end()
    c.write("sway-screencast-cursor.json", 22_600_000)
    return moved_at


def sway_inject_motion(shown_at):
    """A pointer motion through the wlroots virtual pointer, in the shape
    `dsido wlr inject move --by 40,0` writes it, requested seven milliseconds
    before the screen cast of the fixture above delivered a buffer with a new
    cursor position. Written by this script and taken on no desktop."""
    requested = shown_at - 7_000_000
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, requested - 6_000_000,
                "2026-11-28T17:20:36.058334912+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.begin("inject-wlr")
    c.record("action", m(
        ("action", s("move")), ("dx", i32(40)), ("dy", i32(0)),
        ("extent", m(("width", u32(1920)), ("height", u32(1080)))),
        ("steps_planned", u64(1)),
    ), kind=OP, advance=1_000_000, stamps=[c.stamp("requested")])
    c.record("global_bound", m(("interface", s("zwlr_virtual_pointer_manager_v1")),
                               ("version", u32(2))), kind=OP, advance=600_000)
    at(c, requested + 50_000)
    time_ms = requested // 1_000_000 % 2**32
    c.record("motion", m(("seq", u64(0)), ("dx", i32(40)), ("dy", i32(0)),
                         ("time_ms", u32(time_ms))),
             kind=OP, advance=0, correlation={"positional": 0},
             stamps=[c.stamp("requested", requested),
                     c.stamp("time", time_ms * 1_000_000, clock="client_monotonic"),
                     c.stamp("sent")])
    c.end(advance=4_000_000)
    c.write("sway-inject-motion.json", 3_900_000, tool="dsido")


def gnome_screencast_markers():
    """What `dsisee capture probe --route portal --modifiers linear
    --read-markers` writes where the stream's buffers are linear DMA-BUFs the
    client library left unmapped."""
    c = Capture("example-gnome-gpu", GPU_MACHINE, GPU_BOOT, 31_200_000_000_000,
                "2026-11-28T16:41:09.662015338+00:00")
    linear_cast(c, 9)
    c.write("gnome-screencast-markers.json", 88_400_000)


def sway_two_outputs():
    """What the capture part of `dsisee observe` records on a machine with two
    monitors: Three frames of each output, one after the other."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 6_400_000_000_000,
                "2026-11-28T12:05:44.901337120+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    registry(c, WLROOTS_GLOBALS)
    c.begin("wlr-screencopy")
    for output_global, name in ((6, "DP-1"), (9, "HDMI-A-1")):
        out = {"kind": "output", "id": output_global, "phase": "updated"}
        c.record("wl_output.name", m(("name", s(name))), kind="event",
                 advance=700_000 if output_global == 6 else 1_000, resource=out)
        c.record("wl_output.description", m(("description", s(f"Example Display ({name})"))),
                 kind="event", advance=1_000, resource=out)
    wlr_screencopy(c, 6, "DP-1", 2560, 1440, 3, 6402, alone=False)
    wlr_screencopy(c, 9, "HDMI-A-1", 1920, 1080, 3, 6402, first=3, alone=False)
    c.end()
    c.write("sway-two-outputs.json", 9_800_000)


# ── Long runs and loads ─────────────────────────────────────────────────────

CPU_COLUMNS = ("user", "nice", "system", "idle", "iowait", "irq", "softirq", "steal", "guest",
               "guest_nice")
PEER_SOURCE = ("SO_PEERCRED of the Wayland socket, read once when the command started, then "
               "/proc/<pid>/stat at each reading")
HOLDER_SOURCE = ("the process that holds the server end of the instrument's Wayland connection, "
                 "found once when the command started through NETLINK_SOCK_DIAG and "
                 "/proc/<pid>/fd, then /proc/<pid>/stat at each reading")
CREATOR_SOURCE = ("SO_PEERCRED of the instrument's Wayland connection, which names the process "
                  "that set the display socket listening, read once when the command started")
LISTENER_SOURCE = ("the process that holds the listening Wayland socket, found once when the "
                   "command started through /proc/net/unix and /proc/<pid>/fd, then "
                   "/proc/<pid>/stat at each reading")
LISTENING_SOURCE = ("/proc/net/unix, the one listening line bound to the display's path, then "
                    "/proc/<pid>/fd, read once when the command started")
UNIX_DIAG_NOT_LOADED = ("the kernel's unix_diag is not in /proc/modules nor in modules.builtin, and "
                        "a request for a Unix socket would have the kernel load it")


def processor_times(cpu, process, found=None, by_listener=None):
    """The counters a build that records them adds to a machine_state: The ten
    columns of the first line of /proc/stat, and of the compositor's process its
    number, name, utime, stime and starttime, all in clock ticks at 100 a second.
    `found` is, for a build that looks up the holder of the server end of its
    connection, the socket's creator (pid, comm) and the one holder found (pid,
    ppid, comm), which is taken; None for a build from before the lookup, whose
    process is the socket's creator. `by_listener` is, for a build that also looks
    up the holders of the listening socket and found the compositor that way where
    unix_diag was not loaded, the socket's creator (pid, comm), the display's path
    and the holders of the listening socket (pid, ppid, comm), of which the child of
    the creator is taken."""
    pid, comm, utime, stime, started = process
    how = [("source", s(PEER_SOURCE))]
    found_members = []
    if found is not None:
        (creator_pid, creator_comm), (holder_pid, holder_ppid, holder_comm) = found
        how = [("source", s(HOLDER_SOURCE)), ("found_by", s("connection_peer"))]
        found_members = [
            ("socket_creator", m(("source", s(CREATOR_SOURCE)), ("pid", i32(creator_pid)),
                                 ("uid", u32(1000)), ("comm", s(creator_comm)))),
            ("connection_peer", m(
                ("client_inode", u64(88_001)), ("peer_inode", u64(88_002)),
                ("holders", lst([m(("pid", i32(holder_pid)), ("ppid", i32(holder_ppid)),
                                   ("comm", s(holder_comm)))])),
                ("processes_searched", u64(412)), ("processes_not_readable", u64(160)),
                ("taken", i32(holder_pid)),
                ("taken_because", s("the one process that holds socket:[88002]")),
            )),
        ]
    if by_listener is not None:
        (creator_pid, creator_comm), path, holders = by_listener
        how = [("source", s(LISTENER_SOURCE)), ("found_by", s("listening_holder")),
               ("why_not_connection_peer", s(UNIX_DIAG_NOT_LOADED))]
        found_members = [
            ("socket_creator", m(("source", s(CREATOR_SOURCE)), ("pid", i32(creator_pid)),
                                 ("uid", u32(1000)), ("comm", s(creator_comm)))),
            ("connection_peer", not_read(UNIX_DIAG_NOT_LOADED)),
            ("listening_socket", m(
                ("source", s(LISTENING_SOURCE)), ("path", s(path)),
                ("lines_read", u64(806)), ("lines_not_read", u64(0)),
                ("lines_with_path", u64(31)), ("listening_inodes", lst([u64(41_203)])),
                ("inode", u64(41_203)),
                ("holders", lst([m(("pid", i32(h_pid)), ("ppid", i32(h_ppid)), ("comm", s(h_comm)))
                                 for h_pid, h_ppid, h_comm in holders])),
                ("processes_searched", u64(398)), ("processes_not_readable", u64(171)),
                ("taken", i32(pid)),
                ("taken_because", s(f"socket:[41203] is held by the process SO_PEERCRED named "
                                    f"({creator_pid}) and by a child of it, and the child is "
                                    f"taken")),
            )),
        ]
    return [
        ("clock_ticks_per_second", u64(100)),
        ("cpu_ticks", m(*[(name, u64(value)) for name, value in zip(CPU_COLUMNS, cpu)])),
        ("compositor_process", m(
            *how, ("pid", i32(pid)), ("comm", s(comm)),
            ("utime_ticks", u64(utime)), ("stime_ticks", u64(stime)),
            ("starttime_ticks", u64(started)),
        )),
        *found_members,
    ]


def machine_state(c, when, load_one, loads, available_kb=20_480_000, inhibitors=None, times=None,
                  found=None, by_listener=None):
    """The machine's state as a long run and a load record it, at one end of the run.
    `loads` is the notes of the `dsido load` commands that were running, and
    `inhibitors` those of the commands that held an idle inhibitor; None for a
    capture of a build from before those were listed. `times` is what
    processor_times() takes; None for a capture of a build from before the
    processor times were recorded."""
    c.tick(60_000)
    c.records.append({
        "mechanism_id": "machine-state",
        "finding_prefix": "machine.state",
        "member": "machine_state",
        "kind": "snapshot",
        "stamps": [c.stamp("observed")],
        "instrument_arrival_ns": c.now,
        "batch_ref": None,
        "correlation": None,
        "resource": None,
        "payload": m(
            ("when", s(when)), ("processors", u64(8)), ("processors_available", u64(8)),
            ("load_average", m(("one_minute", f64(load_one)), ("five_minutes", f64(load_one)),
                               ("fifteen_minutes", f64(0.4)), ("runnable", u64(1 + len(loads))),
                               ("entities", u64(812)))),
            ("memory", m(("total_kb", u64(32_768_000)), ("available_kb", u64(available_kb)),
                         ("free_kb", u64(9_216_000)), ("swap_free_kb", u64(8_388_604)))),
            ("loads_running", lst(loads)),
            *([] if inhibitors is None else [("inhibitors_running", lst(inhibitors))]),
            *([] if times is None else processor_times(*times, found=found,
                                                       by_listener=by_listener)),
        ),
    })
    listed = [d for d in c.dissectors if d["mechanism_id"] == "machine-state"]
    if listed:
        listed[0]["record_count"] += 1
    else:
        c._outcome("machine-state", "ran", 1, None, None)


CPU_LOAD_NOTE = m(("kind", s("cpu")), ("workers", u64(4)), ("pid", u64(4242)),
                  ("started_ns", u64(5_099_000_000_000)), ("duration_ms", u64(600_000)))


def soak_frames(c, frames, before=None):
    """The records a figure over time is read from, for a long run through
    wlr-screencopy: Each frame's request and its ready event, and nothing else of the
    frame, which keeps a run of minutes small enough to be a fixture. `frames` is the
    time from each frame's ready event to the next one's, in milliseconds. `before`
    maps a frame's number to what is recorded just before its request, which is how
    the watch of the session writes among the frames."""
    c.begin("wlr-screencopy")
    for serial, period_ms in enumerate(frames):
        if before and serial in before:
            before[serial](c)
        c.record("capture_output", m(
            ("output_global", u32(6)), ("output_name", s("DP-1")), ("overlay_cursor", b(False)),
        ), kind=OP, advance=period_ms * 1_000_000 - 16_000_000, batch_ref=serial,
            correlation={"id": serial}, resource={"kind": "frame", "id": serial, "phase": "created"})
        c.records[-1]["stamps"] = [c.stamp("requested")]
        c.record("ready", m(("tv_sec_hi", u32(0)), ("tv_sec_lo", u32(0)), ("tv_nsec", u32(0))),
                 kind="event", advance=16_000_000, batch_ref=serial, correlation={"id": serial},
                 resource={"kind": "frame", "id": serial, "phase": "updated"})
    c.end()


def soak_asked(duration_ms, cap=4 * 1024 ** 3):
    return {"command": "capture observe", "duration_ms": duration_ms, "size_cap_bytes": cap}


def soak_capture(start_ns, timestamp):
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, start_ns, timestamp)
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    return c


def soak_sway_idle():
    """A long run on an idle machine: Four frames a second for 110 seconds, evenly."""
    c = soak_capture(5_000_000_000_000, "2026-11-28T10:02:11.004118220+00:00")
    machine_state(c, "start", 0.21, [])
    soak_frames(c, [250] * 440)
    machine_state(c, "end", 0.26, [])
    c.write_stream("soak-sway-idle.jsonl", 2_840_000_000, soak_asked(110_000))


def soak_sway_loaded():
    """The same run beside `dsido load cpu --workers 4`: The rate halves after 50
    seconds, and one frame takes three seconds."""
    c = soak_capture(5_100_000_000_000, "2026-11-28T10:06:40.730551093+00:00")
    # Eight processors for 110 seconds are 88,000 ticks, of which the four
    # workers of the load take half; 35 were stolen, as on a virtual machine.
    machine_state(c, "start", 3.82, [CPU_LOAD_NOTE], times=(
        (812_000, 1_200, 201_000, 9_400_000, 3_100, 0, 2_050, 120, 0, 0),
        (1211, "sway", 30_410, 9_880, 2_104)))
    soak_frames(c, [250] * 200 + [500] * 40 + [3000] + [500] * 74)
    machine_state(c, "end", 4.11, [CPU_LOAD_NOTE], times=(
        (857_100, 1_200, 203_300, 9_440_300, 3_140, 0, 2_075, 155, 0, 0),
        (1211, "sway", 31_360, 10_120, 2_104)))
    c.write_stream("soak-sway-loaded.jsonl", 3_120_000_000, soak_asked(110_000))


def soak_sway_capped():
    """A run asked to last an hour whose file reached a small cap after five seconds."""
    c = soak_capture(5_300_000_000_000, "2026-11-28T10:20:05.118004772+00:00")
    machine_state(c, "start", 0.3, [])
    soak_frames(c, [250] * 20)
    machine_state(c, "end", 0.3, [])
    c.dissectors[-1]["cut_short_by"] = "size_cap"
    c.write_stream("soak-sway-capped.jsonl", 96_000_000, soak_asked(3_600_000, cap=8_192),
                   ended="size_cap")


def soak_sway_killed():
    """A run that was killed: No closing line, and half a line at the end."""
    c = soak_capture(5_400_000_000_000, None)
    machine_state(c, "start", 0.3, [])
    soak_frames(c, [250] * 12)
    c.write_stream("soak-sway-killed.jsonl", 0, soak_asked(3_600_000), closed=False, torn=True)


SESSION_PATH = "/org/freedesktop/login1/session/_34"


def session_record(c, member, payload, kind="event", advance=30_000, stamps=None,
                   mechanism="session-state"):
    """One record of the watch of the instrument's own session, which runs beside
    a dissector and is listed like one, or of an idle inhibitor's driver."""
    c.tick(advance)
    c.records.append({
        "mechanism_id": mechanism,
        "finding_prefix": DISSECTORS[mechanism][0],
        "member": member,
        "kind": kind,
        "stamps": stamps if stamps is not None else [c.stamp("observed")],
        "instrument_arrival_ns": c.now,
        "batch_ref": None,
        "correlation": None,
        "resource": None,
        "payload": payload,
    })
    listed = [d for d in c.dissectors if d["mechanism_id"] == mechanism]
    if listed:
        listed[0]["record_count"] += 1
    else:
        c._outcome(mechanism, "ran", 1, None, None)


def own_session(c, when, locked, idle=False, inhibitors=(), signals=None):
    """The session as the watch of a build from before 2026-11-28 read it, at its
    start or its end: The session of the instrument's own process, under the member
    `own_session`. A terminal of a desktop is in no session's scope, so logind names
    none for the process and the user's display session is taken. Later builds
    look for the display session first (`display_session`, below), and a reader
    must go on reading this form."""
    found = [
        ("found_by", s("display_session")),
        ("object_path", s(SESSION_PATH)),
        ("asked", lst([
            m(("what", s("GetNameOwner")), ("answered", s(":1.8"))),
            m(("what", s("GetSessionByPID")), ("answered", not_read(
                "failed: calling org.freedesktop.login1.Manager.GetSessionByPID: "
                "org.freedesktop.login1.NoSessionForPID: PID 4410 does not belong to any "
                "known session"))),
            m(("what", s("GetUserByPID")), ("answered", s("/org/freedesktop/login1/user/_1000"))),
            m(("what", s("User.Display")), ("answered", s(SESSION_PATH))),
        ])),
    ] if when == "start" else [("object_path", s(SESSION_PATH))]
    session_record(c, "own_session", m(
        ("when", s(when)), *found,
        ("session_id", s("4")), ("type", s("wayland")), ("class", s("user")),
        ("state", s("active")), ("active", b(True)), ("idle_hint", b(idle)),
        ("locked_hint", b(locked)), ("idle_since_monotonic_us", u64(0)),
        ("watching", b(True)), ("inhibitors_running", lst(list(inhibitors))),
        *([] if signals is None else [("signals_recorded", u64(signals))]),
    ), kind="snapshot")


USER_PATH = "/org/freedesktop/login1/user/_1000"
BY_COMPOSITOR = "GetSessionByPID of the compositor"
BY_OWN_PID = "GetSessionByPID of the instrument"
NO_SESSION_FOR = ("failed: calling org.freedesktop.login1.Manager.GetSessionByPID: "
                  "org.freedesktop.login1.NoSessionForPID: PID {} does not belong to any "
                  "known session")


def candidate(path, named_by, sid, kind, seat, remote, chosen, own):
    return m(
        ("object_path", s(path)), ("named_by", lst([s(by) for by in named_by])),
        ("session_id", s(sid)), ("type", s(kind)), ("class", s("user")), ("seat", s(seat)),
        ("state", s("active")), ("active", b(True)), ("remote", b(remote)),
        ("chosen", b(chosen)), ("instruments_own", b(own)),
    )


def session_properties(sid, kind, seat, remote, locked, idle, state="active", active=True):
    return [
        ("session_id", s(sid)), ("type", s(kind)), ("class", s("user")), ("seat", s(seat)),
        ("remote", b(remote)), ("state", s(state)), ("active", b(active)),
        ("idle_hint", b(idle)), ("locked_hint", b(locked)), ("idle_since_monotonic_us", u64(0)),
    ]


def display_session(c, when, locked, idle=False, inhibitors=(), signals=None):
    """The display session as the watch reads it on Sway, started from a terminal
    of the session: The compositor is in the session's scope, so logind names
    the session for the process on the other end of the Wayland socket, and the
    instrument's own process is in the same one."""
    found = [
        ("found_by", s("compositor_pid")),
        ("chosen_because", s("logind named it as the session of the process on the other end "
                             "of the Wayland socket, which is the compositor")),
        ("object_path", s(SESSION_PATH)),
        ("asked", lst([
            m(("what", s("GetNameOwner")), ("answered", s(":1.8"))),
            m(("what", s("SO_PEERCRED of the Wayland socket")), ("answered", s("1203"))),
            m(("what", s(BY_COMPOSITOR)), ("answered", s(SESSION_PATH))),
            m(("what", s("GetUserByPID")), ("answered", s(USER_PATH))),
            m(("what", s("User.Display")), ("answered", s(SESSION_PATH))),
            m(("what", s("User.Sessions")), ("answered", s(SESSION_PATH))),
            m(("what", s(BY_OWN_PID)), ("answered", s(SESSION_PATH))),
        ])),
        ("candidates", lst([candidate(
            SESSION_PATH, [BY_COMPOSITOR, "User.Display", "User.Sessions", BY_OWN_PID],
            "4", "wayland", "seat0", False, True, True)])),
        ("instrument_in_display_session", b(True)),
    ] if when == "start" else [("object_path", s(SESSION_PATH))]
    session_record(c, "display_session", m(
        ("when", s(when)), *found,
        *session_properties("4", "wayland", "seat0", False, locked, idle),
        ("watching", b(True)), ("inhibitors_running", lst(list(inhibitors))),
        *([] if signals is None else [("signals_recorded", u64(signals))]),
    ), kind="snapshot")


def output_power(c, mode):
    session_record(c, "output_power_mode", m(
        ("global", u32(6)), ("name", s("DP-1")),
        ("mode", m(("raw", u32(1 if mode == "on" else 0)), ("name", s(mode)))),
    ))


def session_went_idle(c):
    """What a desktop's idle timer does to a session, as its watch records it: The
    idle hint with logind's own time of it, the request to lock, the locked hint,
    and the output switched off."""
    session_record(c, "session_changed", m(
        ("changed", m(("IdleHint", b(True)),
                      ("IdleSinceHint", u64(1_795_863_800_000_000)),
                      ("IdleSinceHintMonotonic", u64(c.now // 1000)))),
        ("invalidated", lst([])),
    ), stamps=[c.stamp("idle_since", c.now // 1000 * 1000, clock="kernel_monotonic"),
               {"clock": "instrument_arrival", "value_ns": c.now + 30_000, "role": "observed"}])
    session_record(c, "session_signal", m(("signal", s("Lock"))))
    session_record(c, "session_changed", m(
        ("changed", m(("LockedHint", b(True)))), ("invalidated", lst([])),
    ), advance=180_000_000)
    output_power(c, "off")


def soak_sway_locked():
    """The run of 2026-11-28 in small: `dsisee capture observe --soak 110s` that
    delivers four frames a second for a minute, and then the desktop's idle timer
    locks the session and switches the output off. One frame takes five seconds
    and the rest come every two. The watch of the session is in the stream, among
    the frames, where each thing happened. It is the watch of the build that made
    that run, which followed the session of the instrument's own process
    (`own_session`), and is kept in that form."""
    c = soak_capture(5_800_000_000_000, "2026-11-28T11:04:20.118330412+00:00")
    machine_state(c, "start", 0.22, [], inhibitors=[])
    own_session(c, "start", locked=False)
    session_record(c, "output_power_watch", m(
        ("interface", s("zwlr_output_power_manager_v1")), ("outputs_watched", u64(1)),
    ), kind="snapshot")
    output_power(c, "on")
    soak_frames(c, [250] * 240 + [5000] + [2000] * 22, before={240: session_went_idle})
    own_session(c, "end", locked=True, idle=True, signals=3)
    machine_state(c, "end", 0.19, [], inhibitors=[])
    c.write_stream("soak-sway-locked.jsonl", 1_940_000_000, soak_asked(110_000))


INHIBIT_NOTE = m(("command", s("session inhibit")), ("what", s("idle")),
                 ("interfaces", s("logind")), ("pid", u64(4410)),
                 ("started_ns", u64(5_900_000_400_000)))


def sway_session_inhibit():
    """What `dsido session inhibit --duration 10m` writes on a session with no
    screen saver service: logind gives its lock, the session bus has no owner
    for the name, and five minutes in the session locks all the same."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 5_900_000_000_000,
                "2026-11-28T11:20:02.440218903+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    display_session(c, "start", locked=False)
    session_record(c, "output_power_watch", m(
        ("interface", s("zwlr_output_power_manager_v1")), ("outputs_watched", u64(1)),
    ), kind="snapshot")
    output_power(c, "on")

    def op(member, payload, advance=40_000, stamps=None):
        session_record(c, member, payload, kind=OP, advance=advance, stamps=stamps,
                       mechanism="inhibit-idle")

    op("action", m(("action", s("inhibit")), ("what", s("idle")),
                   ("duration_ms", u64(600_000)), ("who", s("dsido")),
                   ("why", s("a measurement of the desktop is running"))))
    asked = c.tick(310_000)
    c.tick(1_240_000)
    held_from = c.now
    op("inhibitor", m(
        ("interface", s("logind")),
        ("call", s('org.freedesktop.login1.Manager.Inhibit("idle", "dsido", "a measurement '
                   'of the desktop is running", "block")')),
        ("held", b(True)),
        ("answered", s("a file descriptor that holds the lock while it is open")),
        ("what", s("idle")), ("mode", s("block")),
        ("idle_action", s("ignore")), ("idle_action_usec", u64(1_800_000_000)),
        ("block_inhibited_after", s("idle")),
    ), advance=0, stamps=[c.stamp("requested", asked), c.stamp("answered")])
    names = [("org.freedesktop.ScreenSaver", False), ("org.freedesktop.PowerManagement.Inhibit", False),
             ("org.gnome.SessionManager", False), ("org.gnome.ScreenSaver", True),
             ("org.kde.Solid.PowerManagement.PolicyAgent", False), ("org.kde.screensaver", False),
             ("org.xfce.ScreenSaver", False)]
    op("inhibitor_names", m(("bus", s("session")), ("names", lst([
        m(("name", s(name)), ("owner", {"null": None}), ("activatable", b(can)))
        for name, can in names
    ]))), advance=2_100_000)
    c.records[-1]["kind"] = "snapshot"
    asked = c.tick(60_000)
    op("inhibitor", m(
        ("interface", s("screen_saver")), ("call", s("org.freedesktop.ScreenSaver.Inhibit")),
        ("held", b(False)),
        ("answered", s("not available: org.freedesktop.ScreenSaver has no owner on the session "
                       "bus, and it was not called, since a call would have the bus start a "
                       "service")),
        ("fault_kind", s("not available")),
    ), advance=20_000, stamps=[c.stamp("requested", asked), c.stamp("answered", asked + 20_000)])
    op("inhibitor_announced", m(
        ("note", s("/run/user/1000/lamco-dsi-tools/inhibit-4410.json"))))
    c.tick(300_000_000_000)
    session_went_idle(c)
    c.tick(299_000_000_000)
    asked = c.tick(50_000)
    op("inhibitor_released", m(
        ("interface", s("logind")), ("how", s("the lock's file descriptor was closed")),
        ("released", b(True)), ("block_inhibited_after", s("")),
    ), advance=900_000, stamps=[c.stamp("requested", asked), c.stamp("answered", asked + 900_000)])
    op("inhibit_ended", m(("how", s("duration_elapsed"))), advance=30_000,
       stamps=[c.stamp("held_from", held_from), c.stamp("held_until", c.now + 30_000)])
    for d in c.dissectors:
        if d["mechanism_id"] == "inhibit-idle":
            d["took"] = {"start": c.stamp("dissector_start", c.start + 600_000),
                         "end": c.stamp("dissector_end"),
                         "spans_two_clocks": False, "uncertainty_ns": None}
    display_session(c, "end", locked=True, idle=True, signals=3)
    c.write("sway-session-inhibit.json", 38_000_000, tool="dsido")


KWIN_GRAPHICAL = "/org/freedesktop/login1/session/_31"
KWIN_SSH = "/org/freedesktop/login1/session/_37"


def kwin_watch_from_remote_shell():
    """The session watch of a command started from an SSH login on KWin 6.8.2,
    the case of 2026-11-28: The shell has no Wayland socket in its environment,
    so the kernel names no compositor, and the user's object names the graphical
    session on seat0 as its display session. That one is followed, and it locks
    five minutes in. The SSH session, which is the instrument's own, is read at
    both ends and recorded apart, and stays unlocked throughout."""
    c = Capture("example-plasma-new", KWIN_MACHINE, KWIN_BOOT, 6_200_000_000_000,
                "2026-11-28T15:41:07.902114556+00:00")
    c.environment = environment(None, 1000, ["session_bus", "system_bus"])
    c.instrument_clock_id = 1
    session_record(c, "display_session", m(
        ("when", s("start")),
        ("found_by", s("display_session")),
        ("chosen_because", s("the Display property of the user object names it, and logind "
                             "named no session for a compositor's process")),
        ("object_path", s(KWIN_GRAPHICAL)),
        ("asked", lst([
            m(("what", s("GetNameOwner")), ("answered", s(":1.6"))),
            m(("what", s("SO_PEERCRED of the Wayland socket")), ("answered", not_read(
                "not available: no Wayland display: WAYLAND_DISPLAY is not set"))),
            m(("what", s("GetUserByPID")), ("answered", s(USER_PATH))),
            m(("what", s("User.Display")), ("answered", s(KWIN_GRAPHICAL))),
            m(("what", s("User.Sessions")), ("answered", s(KWIN_SSH + " " + KWIN_GRAPHICAL))),
            m(("what", s(BY_OWN_PID)), ("answered", s(KWIN_SSH))),
        ])),
        ("candidates", lst([
            candidate(KWIN_GRAPHICAL, ["User.Display", "User.Sessions"],
                      "1", "wayland", "seat0", False, True, False),
            candidate(KWIN_SSH, ["User.Sessions", BY_OWN_PID],
                      "7", "tty", "", True, False, True),
        ])),
        ("instrument_in_display_session", b(False)),
        *session_properties("1", "wayland", "seat0", False, False, False),
        ("watching", b(True)), ("inhibitors_running", lst([])),
    ), kind="snapshot")

    def instrument_session(when):
        session_record(c, "instrument_session", m(
            ("when", s(when)), ("object_path", s(KWIN_SSH)),
            ("display_session", s(KWIN_GRAPHICAL)),
            ("what", s("the session of the instrument's own process, which is another than "
                       "the display session: The command was started from outside it")),
            *session_properties("7", "tty", "", True, False, False),
        ), kind="snapshot")

    instrument_session("start")
    session_record(c, "output_power_watch", m(
        ("interface", s("zwlr_output_power_manager_v1")),
        ("outputs_watched", not_read("there is no Wayland display: WAYLAND_DISPLAY is not set")),
    ), kind="snapshot")
    c.tick(300_000_000_000)
    session_record(c, "session_signal", m(("signal", s("Lock"))))
    session_record(c, "session_changed", m(
        ("changed", m(("LockedHint", b(True)))), ("invalidated", lst([])),
    ), advance=160_000_000)
    c.tick(120_000_000_000)
    session_record(c, "display_session", m(
        ("when", s("end")), ("object_path", s(KWIN_GRAPHICAL)),
        *session_properties("1", "wayland", "seat0", False, True, False),
        ("watching", b(True)), ("inhibitors_running", lst([])),
        ("signals_recorded", u64(2)),
    ), kind="snapshot")
    instrument_session("end")
    c.write("kwin-watch-from-remote-shell.json", 21_000_000)


def soak_gnome_portal():
    """A long run through the portal route, which is the one GNOME has: `dsisee
    capture observe --route portal --modifiers linear --read-markers --soak
    2m` beside the animation, two buffers a second, each a linear DMA-BUF read
    through the helper. The session's records are in the stream before the
    PipeWire stream's, and each buffer is followed by what was read of it."""
    c = Capture("example-gnome-gpu", GPU_MACHINE, GPU_BOOT, 31_500_000_000_000,
                "2026-11-28T16:46:12.118440127+00:00")
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    machine_state(c, "start", 0.31, [])
    linear_cast(c, 236, period=500_000_000, refused_at=None)
    machine_state(c, "end", 0.35, [])
    c.write_stream("soak-gnome-portal.jsonl", 1_960_000_000,
                   {"command": "capture observe", "duration_ms": 120_000,
                    "size_cap_bytes": 4 * 1024 ** 3})


# A pair taken beside each other, as the live runs of 2026-11-28 were: The
# animation presents for thirty seconds, and the capture, started two seconds
# into it, outlasts it by three, in which the still screen gives a frame a
# second.
PAIRED_ANIMATION_START = 5_600_000_000_000
PAIRED_COMMITS = 600
PAIRED_PERIOD_MS = 50
PAIRED_TAIL = 3


def soak_sway_paired_animate():
    """`dsido screen animate --rate 20 --soak 30s` as a stream, cut to what says
    when it was presenting: The window, the action, and each commit."""
    c = soak_capture(PAIRED_ANIMATION_START, "2026-11-28T10:31:02.640118305+00:00")
    machine_state(c, "start", 0.22, [])
    c.begin("animate-screen")
    window_opening(c, "dsido screen animate", "dsido-screen-animate", "animation", "marker")
    window_configured(c)
    c.record("action", m(
        ("action", s("animate")), ("rate_hz", u32(20)),
        ("period_ns", u64(PAIRED_PERIOD_MS * 1_000_000)), ("pattern", s("marker")),
        ("duration_ms", u64(30_000)),
    ), kind=OP, advance=150_000, stamps=[c.stamp("observed")])
    first = PAIRED_ANIMATION_START + 1_000_000_000
    for commit in range(PAIRED_COMMITS):
        due = first + commit * PAIRED_PERIOD_MS * 1_000_000
        at(c, due + 60_000)
        c.record("commit", m(("commit", u64(commit)), ("tick", u64(commit)),
                             ("marker", u64(commit))),
                 kind=OP, advance=0, stamps=[c.stamp("deadline", due), c.stamp("requested")])
    c.record("animation_ended", m(("how", s("duration_elapsed")),
                                  ("commits", u64(PAIRED_COMMITS))),
             kind="event", advance=40_000_000)
    c.end()
    machine_state(c, "end", 0.27, [])
    c.write_stream("soak-sway-paired-animate.jsonl", 310_000_000,
                   {"command": "screen animate", "duration_ms": 30_000,
                    "size_cap_bytes": 4 * 1024 ** 3}, tool="dsido")


def soak_sway_paired_capture():
    """`dsisee capture observe --soak 32s` beside that animation: Twenty frames a
    second while it presented, and then three of a screen that had gone still."""
    c = soak_capture(PAIRED_ANIMATION_START + 2_000_000_000,
                     "2026-11-28T10:31:04.650230117+00:00")
    machine_state(c, "start", 0.24, [])
    while_presenting = (PAIRED_COMMITS * PAIRED_PERIOD_MS - 1_000) // PAIRED_PERIOD_MS - 1
    soak_frames(c, [PAIRED_PERIOD_MS] * while_presenting + [1000] * PAIRED_TAIL)
    machine_state(c, "end", 0.26, [])
    c.write_stream("soak-sway-paired-capture.jsonl", 880_000_000, soak_asked(32_000))


def soak_sway_until_file():
    """A run asked to last ten minutes that ended when the file named with
    --until-file appeared, five seconds in."""
    c = soak_capture(5_700_000_000_000, "2026-11-28T10:40:19.300417726+00:00")
    machine_state(c, "start", 0.3, [])
    soak_frames(c, [250] * 20)
    machine_state(c, "end", 0.3, [])
    c.dissectors[-1]["cut_short_by"] = "until_file"
    c.write_stream("soak-sway-until-file.jsonl", 96_000_000, soak_asked(600_000),
                   ended="until_file")


def sway_load_cpu():
    """What `dsido load cpu --workers 4 --duration 10m` writes."""
    c = Capture("example-sway", SWAY_MACHINE, SWAY_BOOT, 5_098_990_000_000,
                "2026-11-28T10:16:39.300127744+00:00")
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    c.instrument_clock_id = 1
    machine_state(c, "start", 0.24, [], times=(
        (812_000, 1_200, 201_000, 9_400_000, 3_100, 0, 2_050, 0, 0, 0),
        (1211, "sway", 30_410, 9_880, 2_104)))
    c.begin("load-cpu")
    c.record("action", m(("action", s("load")), ("kind", s("cpu")),
                         ("duration_ms", u64(600_000)), ("workers", u32(4))), kind=OP)
    began = c.tick(180_000)
    c.record("load_started", m(("workers", u32(4))), kind=OP, advance=210_000,
             stamps=[c.stamp("load_started", began)])
    c.record("load_announced", m(("announced", b(True))), kind=OP, advance=140_000)
    c.tick(600_000_000_000)
    steps = [41_211_330_560, 41_198_944_256, 40_904_671_232, 41_230_532_608]
    for worker, counted in enumerate(steps):
        c.tick(45_000)
        c.record("worker_ended", m(("worker", u32(worker)), ("steps", u64(counted))), kind=OP,
                 advance=0, stamps=[c.stamp("worker_started", began + 30_000 * (worker + 1)),
                                    c.stamp("worker_ended")])
    c.tick(80_000)
    c.record("load_ended", m(
        ("how", s("duration_elapsed")), ("instrument_cpu_ns", u64(2_399_412_000_000)),
        ("instrument_cpu_total_ns", u64(2_399_431_000_000)), ("steps", u64(sum(steps))),
    ), kind=OP, advance=0, stamps=[c.stamp("load_started", began), c.stamp("load_ended")])
    c.end()
    machine_state(c, "end", 4.02, [], times=(
        (1_053_000, 1_200, 202_900, 9_636_800, 3_220, 0, 2_230, 0, 0, 0),
        (1211, "sway", 30_720, 9_975, 2_104)))
    c.write("sway-load-cpu.json", 2_399_440_000_000, tool="dsido")


def kwin_witness_by_peer():
    """`dsisee input witness --duration 10s` on KWin by a build that finds the
    compositor's process as the holder of the server end of its own connection:
    The wrapper made the socket (SO_PEERCRED names it), and kwin_wayland, its
    child, is the one process that holds the end, so its processor time is the
    one recorded. The 0.37 s it spent are made up."""
    start = 9_600_000_000_000
    c = Capture("example-kwin", KWIN_MACHINE, KWIN_BOOT, start,
                "2026-12-04T15:20:11.904771032+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-0", 1000, EVERYTHING)
    found = ((1309, "kwin_wayland_wr"), (1317, 1309, "kwin_wayland"))
    machine_state(c, "start", 0.41, [], inhibitors=[], times=(
        (402_000, 900, 88_000, 4_100_000, 1_200, 0, 700, 0, 0, 0),
        (1317, "kwin_wayland", 12_040, 3_310, 1_876)), found=found)
    c.begin("input-witness")
    c.record("window_requested", m(
        ("title", s("dsisee input witness")), ("app_id", s("dsisee-input-witness")),
        ("fullscreen", b(False)), ("output", {"null": None}), ("presentation_feedback", b(True)),
    ), kind="event", advance=1_500_000)
    c.record("configured", m(("first", b(True)), ("width", u32(640)), ("height", u32(360)),
                             ("states", lst([]))), kind="event", advance=3_300_000)
    c.record("witness_ended", m(("how", s("duration_elapsed")), ("input_events", u64(0))),
             kind="event", advance=10_000_000_000)
    c.end()
    machine_state(c, "end", 0.44, [], inhibitors=[], times=(
        (403_100, 900, 88_310, 4_107_900, 1_200, 0, 704, 0, 0, 0),
        (1317, "kwin_wayland", 12_068, 3_346, 1_876)), found=found)
    c.write("kwin-witness-by-peer.json", 41_000_000)


def kwin_witness_by_listener():
    """`dsisee input witness --duration 10s` on KWin by a build that also looks up
    the holders of the listening socket, on a kernel whose unix_diag is a module
    that is not loaded, so the holder of the connection's server end is not looked
    for. The wrapper made the socket and keeps it, and kwin_wayland, its child,
    holds it too, so the rule takes kwin_wayland. The 0.31 s it spent are made
    up."""
    start = 9_700_000_000_000
    c = Capture("example-kwin", KWIN_MACHINE, KWIN_BOOT, start,
                "2026-12-04T18:02:47.310529118+00:00")
    c.instrument_clock_id = 1
    c.environment = environment("wayland-1", 1000, EVERYTHING)
    by_listener = ((1305, "kwin_wayland_wr"), "/run/user/1000/wayland-1",
                   [(1305, 1290, "kwin_wayland_wr"), (1311, 1305, "kwin_wayland")])
    machine_state(c, "start", 0.38, [], inhibitors=[], times=(
        (512_000, 1_100, 91_000, 4_600_000, 1_300, 0, 750, 0, 0, 0),
        (1311, "kwin_wayland", 9_410, 2_870, 1_702)), by_listener=by_listener)
    c.begin("input-witness")
    c.record("window_requested", m(
        ("title", s("dsisee input witness")), ("app_id", s("dsisee-input-witness")),
        ("fullscreen", b(False)), ("output", {"null": None}), ("presentation_feedback", b(True)),
    ), kind="event", advance=1_500_000)
    c.record("configured", m(("first", b(True)), ("width", u32(640)), ("height", u32(360)),
                             ("states", lst([]))), kind="event", advance=3_300_000)
    c.record("witness_ended", m(("how", s("duration_elapsed")), ("input_events", u64(0))),
             kind="event", advance=10_000_000_000)
    c.end()
    machine_state(c, "end", 0.40, [], inhibitors=[], times=(
        (513_090, 1_100, 91_290, 4_607_950, 1_300, 0, 753, 0, 0, 0),
        (1311, "kwin_wayland", 9_433, 2_878, 1_702)), by_listener=by_listener)
    c.write("kwin-witness-by-listener.json", 41_000_000)


if __name__ == "__main__":
    for fixture in (wlroots_sway, gnome, eis_probe_ready, kde, no_wayland, portal_not_running,
                    dissector_failures, redaction, gnome_screencast, kde_screencast,
                    screencast_stream_unread, sway_output_set, gnome_clipboard_outputs,
                    pair_sway_before, pair_sway_after, remote_desktop_interface_as_drafted,
                    remote_desktop_interface_other_revision, remote_desktop_interface_absent,
                    sway_audio_stream, sway_audio_play, kde_portal_idle, kde_device_globals,
                    kde_device_registry, sway_screen_animate, sway_capture_markers,
                    sway_inject_keys, sway_witness_markers, sway_capture_witness_markers,
                    gnome_virtual_monitor, gnome_virtual_monitor_restored, gnome_output_set,
                    kde_output_set, gnome_screencast_markers,
                    sway_two_outputs, soak_sway_idle, soak_sway_loaded, soak_sway_capped,
                    soak_sway_killed, soak_gnome_portal, sway_load_cpu,
                    soak_sway_paired_animate, soak_sway_paired_capture,
                    soak_sway_until_file, sway_inject_layout_de, soak_sway_locked,
                    sway_session_inhibit, kwin_watch_from_remote_shell,
                    sway_witness_touch, sway_witness_touch_before, sway_inject_touch,
                    sway_inject_touch_wlr, cosmic_capture_dmabuf,
                    cosmic_capture_dmabuf_refused, kwin_witness_by_peer,
                    kwin_witness_by_listener,
                    cosmic_capture_wall_clock):
        fixture()
        print(f"wrote {fixture.__name__}")
    # The clipboard driver's capture answers the read in the watcher's.
    sway_clipboard_set(sway_clipboard_outputs())
    print("wrote sway_clipboard_outputs and sway_clipboard_set")
    # The injector waited for the witness that never had the focus.
    kwin_inject_waited(kwin_witness_unfocused())
    print("wrote kwin_witness_unfocused and kwin_inject_waited")
    # The animation committed each frame the capture of its window shows.
    cosmic_screen_animate(cosmic_window_capture())
    print("wrote cosmic_window_capture and cosmic_screen_animate")
    # The pointer motion is requested just before the cast shows a new position.
    sway_inject_motion(sway_screencast_cursor())
    print("wrote sway_screencast_cursor and sway_inject_motion")
