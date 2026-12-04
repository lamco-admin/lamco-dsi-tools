//! The kernel's side of input, read and never written: The uinput node an
//! injector would open, who the instrument runs as, and the input devices the
//! kernel lists.
//!
//! Nothing here opens a device. The node is looked at with `stat`, which
//! tells its owner and mode and changes nothing; whether this user may open
//! it is then a matter of those bits, and working that out is left to the
//! health summary, which says that it read mode bits and no access control
//! list. The devices come from `/proc/bus/input/devices`, which any user may
//! read. A device under `/devices/virtual/` has no hardware behind it, which
//! is what a uinput device is.

use std::path::Path;

use crate::capture::Gates;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Kind, Native, Record};
use crate::timing;
use crate::transport::{Fault, host};

const MECHANISM: (&str, &str) = ("kernel-input", "input.kernel_input");

const UINPUT_NODE: &str = "/dev/uinput";
const DEVICE_LIST: &str = "/proc/bus/input/devices";

/// Where the kernel puts a device that has no hardware under it.
const VIRTUAL_SYSFS: &str = "/devices/virtual/";

/// One device of the kernel's list, with each line as the kernel wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ListedDevice {
    name: Option<String>,
    bus: Option<String>,
    vendor: Option<String>,
    product: Option<String>,
    version: Option<String>,
    phys: Option<String>,
    sysfs: Option<String>,
    handlers: Vec<String>,
}

/// The devices in the text of `/proc/bus/input/devices`. Blocks are separated
/// by an empty line, and each line starts with a letter that says what it
/// holds.
fn devices_in(list: &str) -> Vec<ListedDevice> {
    list.split("\n\n")
        .filter(|block| !block.trim().is_empty())
        .map(|block| {
            let mut device = ListedDevice::default();
            for line in block.lines() {
                let Some((kind, rest)) = line.split_once(": ") else {
                    continue;
                };
                match kind {
                    "I" => {
                        for (key, value) in rest
                            .split_whitespace()
                            .filter_map(|pair| pair.split_once('='))
                        {
                            let slot = match key {
                                "Bus" => &mut device.bus,
                                "Vendor" => &mut device.vendor,
                                "Product" => &mut device.product,
                                "Version" => &mut device.version,
                                _ => continue,
                            };
                            *slot = Some(value.to_owned());
                        }
                    }
                    "N" => {
                        device.name = rest
                            .strip_prefix("Name=")
                            .map(|name| name.trim_matches('"').to_owned());
                    }
                    "P" => device.phys = value_after(rest, "Phys="),
                    "S" => device.sysfs = value_after(rest, "Sysfs="),
                    "H" => {
                        device.handlers = rest
                            .strip_prefix("Handlers=")
                            .unwrap_or_default()
                            .split_whitespace()
                            .map(str::to_owned)
                            .collect();
                    }
                    _ => {}
                }
            }
            device
        })
        .collect()
}

/// The value of a `Key=value` line, or nothing when the value is empty.
fn value_after(rest: &str, key: &str) -> Option<String> {
    rest.strip_prefix(key)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn text_or_null(value: Option<&String>) -> Native {
    value.map_or(Native::Null, |text| Native::Str(text.clone()))
}

fn device_record(device: &ListedDevice, arrival_ns: u64) -> Record {
    let is_virtual = device
        .sysfs
        .as_ref()
        .map(|sysfs| sysfs.starts_with(VIRTUAL_SYSFS));
    Record::observed_at(
        MECHANISM,
        "input_device",
        Kind::Snapshot,
        Native::Map(vec![
            ("name".to_owned(), text_or_null(device.name.as_ref())),
            ("bus".to_owned(), text_or_null(device.bus.as_ref())),
            ("vendor".to_owned(), text_or_null(device.vendor.as_ref())),
            ("product".to_owned(), text_or_null(device.product.as_ref())),
            ("version".to_owned(), text_or_null(device.version.as_ref())),
            ("phys".to_owned(), text_or_null(device.phys.as_ref())),
            ("sysfs".to_owned(), text_or_null(device.sysfs.as_ref())),
            (
                "handlers".to_owned(),
                Native::List(device.handlers.iter().cloned().map(Native::Str).collect()),
            ),
            (
                "virtual".to_owned(),
                is_virtual.map_or_else(
                    || Native::not_read("the kernel listed no sysfs path for the device"),
                    Native::Bool,
                ),
            ),
        ]),
        arrival_ns,
    )
}

/// The uinput node: Whether it is there, and whose it is.
fn node_record(found: Result<Option<host::Ownership>, Fault>, arrival_ns: u64) -> Record {
    let mut fields = vec![("path".to_owned(), Native::Str(UINPUT_NODE.to_owned()))];
    match found {
        Ok(Some(owned)) => {
            fields.push(("present".to_owned(), Native::Bool(true)));
            fields.push((
                "mode".to_owned(),
                Native::Str(format!("{:04o}", owned.mode)),
            ));
            fields.push(("uid".to_owned(), Native::U32(owned.uid)));
            fields.push(("gid".to_owned(), Native::U32(owned.gid)));
        }
        Ok(None) => fields.push(("present".to_owned(), Native::Bool(false))),
        Err(fault) => fields.push(("present".to_owned(), Native::not_read(fault.to_string()))),
    }
    Record::observed_at(
        MECHANISM,
        "uinput_node",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// Who the instrument runs as, which with the node's owner and mode says
/// whether an injector started by this user could open the node.
fn user_record(ids: Result<host::ProcessIds, Fault>, arrival_ns: u64) -> Record {
    let payload = match ids {
        Ok(ids) => Native::Map(vec![
            ("effective_uid".to_owned(), Native::U32(ids.effective_uid)),
            ("effective_gid".to_owned(), Native::U32(ids.effective_gid)),
            (
                "groups".to_owned(),
                Native::List(ids.groups.into_iter().map(Native::U32).collect()),
            ),
        ]),
        Err(fault) => Native::not_read(fault.to_string()),
    };
    Record::observed_at(
        MECHANISM,
        "instrument_user",
        Kind::Snapshot,
        payload,
        arrival_ns,
    )
}

/// The device list could not be read: One record that says so, in the place
/// of the devices.
fn list_unread_record(fault: &Fault, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "input_devices",
        Kind::Snapshot,
        Native::Map(vec![
            ("path".to_owned(), Native::Str(DEVICE_LIST.to_owned())),
            ("devices".to_owned(), Native::not_read(fault.to_string())),
        ]),
        arrival_ns,
    )
}

fn observe_kernel_input() -> Vec<Record> {
    let mut records = vec![
        node_record(
            host::ownership(Path::new(UINPUT_NODE)),
            timing::monotonic_now_ns(),
        ),
        user_record(host::own_ids(), timing::monotonic_now_ns()),
    ];
    match host::read_text(Path::new(DEVICE_LIST)) {
        Ok(list) => {
            let arrival_ns = timing::monotonic_now_ns();
            records.extend(
                devices_in(&list)
                    .iter()
                    .map(|device| device_record(device, arrival_ns)),
            );
        }
        Err(fault) => records.push(list_unread_record(&fault, timing::monotonic_now_ns())),
    }
    records
}

struct KernelInputDissector {
    descriptor: Descriptor,
}

#[async_trait::async_trait(?Send)]
impl Dissector for KernelInputDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        Ok(observe_kernel_input())
    }
}

/// The kernel input dissector. It reads files any user may read and opens no
/// device, so it has no gate.
pub(crate) fn dissector() -> Box<dyn Dissector> {
    Box::new(KernelInputDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "input",
            transport: "host",
            observability: "polled",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "I: Bus=0019 Vendor=0000 Product=0001 Version=0000\n\
N: Name=\"Power Button\"\n\
P: Phys=LNXPWRBN/button/input0\n\
S: Sysfs=/devices/LNXSYSTM:00/LNXPWRBN:00/input/input0\n\
U: Uniq=\n\
H: Handlers=kbd event0 \n\
B: PROP=0\n\
B: EV=3\n\
\n\
I: Bus=0003 Vendor=0000 Product=0000 Version=0000\n\
N: Name=\"dsido virtual input\"\n\
P: Phys=\n\
S: Sysfs=/devices/virtual/input/input31\n\
U: Uniq=\n\
H: Handlers=sysrq kbd event19 \n\
B: EV=120013\n\
\n";

    #[test]
    fn each_block_of_the_kernels_list_is_one_device_as_written() {
        let devices = devices_in(LIST);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name.as_deref(), Some("Power Button"));
        assert_eq!(devices[0].bus.as_deref(), Some("0019"));
        assert_eq!(devices[0].product.as_deref(), Some("0001"));
        assert_eq!(devices[0].phys.as_deref(), Some("LNXPWRBN/button/input0"));
        assert_eq!(devices[0].handlers, ["kbd", "event0"]);
        // An empty value is no value.
        assert_eq!(devices[1].phys, None);
        assert_eq!(devices[1].handlers, ["sysrq", "kbd", "event19"]);
        assert_eq!(devices_in(""), Vec::new());
    }

    #[test]
    fn a_device_with_no_hardware_under_it_is_marked_virtual() {
        let devices = devices_in(LIST);
        let real = device_record(&devices[0], 5);
        assert_eq!(real.member, "input_device");
        assert_eq!(real.mechanism_id, "kernel-input");
        assert!(matches!(real.field("virtual"), Some(Native::Bool(false))));
        let made = device_record(&devices[1], 5);
        assert!(matches!(made.field("virtual"), Some(Native::Bool(true))));
        assert_eq!(
            made.field("name").and_then(Native::as_str),
            Some("dsido virtual input")
        );
        assert!(matches!(made.field("phys"), Some(Native::Null)));

        let nowhere = device_record(&ListedDevice::default(), 5);
        assert!(nowhere.field("virtual").unwrap().why_not_read().is_some());
    }

    #[test]
    fn the_node_is_recorded_with_its_owner_and_mode_or_as_absent() {
        let there = node_record(
            Ok(Some(host::Ownership {
                mode: 0o660,
                uid: 0,
                gid: 995,
            })),
            1,
        );
        assert_eq!(there.member, "uinput_node");
        assert!(matches!(there.field("present"), Some(Native::Bool(true))));
        assert_eq!(there.field("mode").and_then(Native::as_str), Some("0660"));
        assert_eq!(there.field("gid").and_then(Native::as_u64), Some(995));

        let absent = node_record(Ok(None), 1);
        assert!(matches!(absent.field("present"), Some(Native::Bool(false))));
        assert!(absent.field("mode").is_none());

        let unread = node_record(Err(Fault::failed("reading /dev/uinput: boom")), 1);
        assert!(unread.field("present").unwrap().why_not_read().is_some());
    }

    #[test]
    fn who_the_instrument_runs_as_is_recorded_or_said_to_be_unread() {
        let ids = host::ProcessIds {
            real_uid: 1000,
            effective_uid: 1000,
            real_gid: 1000,
            effective_gid: 1000,
            groups: vec![4, 995],
        };
        let record = user_record(Ok(ids), 2);
        assert_eq!(record.member, "instrument_user");
        assert_eq!(
            record.field("effective_uid").and_then(Native::as_u64),
            Some(1000)
        );
        assert_eq!(record.field("groups").unwrap().to_text(), "[4, 995]");
        assert!(
            user_record(Err(Fault::failed("no status")), 2)
                .payload
                .why_not_read()
                .is_some()
        );
    }

    #[test]
    fn this_machine_can_be_read_and_nothing_is_opened() {
        let records = observe_kernel_input();
        assert_eq!(records[0].member, "uinput_node");
        assert_eq!(records[1].member, "instrument_user");
        assert_eq!(dissector().descriptor().gates, Gates::NONE);
    }
}
