//! The DRM render node a DMA-BUF is allocated on, found from the device
//! number an ext-image-copy-capture session names.
//!
//! A session's `dmabuf_device` event carries a `dev_t`: The device the
//! compositor will access a client's buffer with. The node is found by that
//! number and nothing else: Every character device under `/dev/dri` is
//! examined with `stat`, and the one whose `st_rdev` is the number is the
//! node. No name is assumed for it, and no first node is taken.
//!
//! The number may name a primary node (`card<n>`) and not a render node, and
//! a client allocates on a render node, which needs no rights over the
//! display. The render node of the same device is then the one whose
//! `/sys/dev/char/<major>:<minor>/device` leads to the same place in sysfs as
//! the primary node's: The kernel's own link from a node to its device. What
//! tells a render node from a primary node is the name the kernel gives each
//! (`renderD<n>` and `card<n>`, in `drm_sysfs.c`), which is read off the node
//! that was found by its number.
//!
//! The pure half is [`choose`], which takes what was seen; [`find`] reads it.

use std::path::Path;

use crate::transport::Fault;

/// Where the kernel's device nodes of DRM are.
pub(crate) const DRI_DIR: &str = "/dev/dri";

/// The start of the name the kernel gives a render node.
const RENDER_PREFIX: &str = "renderD";

/// A character device seen under the directory of DRM's nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NodeSeen {
    pub path: String,
    /// Its `st_rdev`.
    pub rdev: u64,
    /// Where sysfs links the node's device to, or nothing when that could
    /// not be read.
    pub device: Option<String>,
}

impl NodeSeen {
    fn is_render_node(&self) -> bool {
        Path::new(&self.path)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(RENDER_PREFIX))
    }
}

/// The render node chosen, with how it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NodeChosen {
    pub path: String,
    pub rdev: u64,
    pub how: String,
}

/// The major number of a `dev_t`, as glibc's `gnu_dev_major` and the
/// kernel's `new_decode_dev` split it: Twelve bits above the low byte, and
/// the bits above 32 that the encoding added for larger numbers.
pub(crate) fn major(dev: u64) -> u32 {
    (((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0x0fff)) as u32
}

/// The minor number of a `dev_t`, as glibc's `gnu_dev_minor` splits it.
pub(crate) fn minor(dev: u64) -> u32 {
    (((dev >> 12) & 0xffff_ff00) | (dev & 0xff)) as u32
}

/// A device number as a person reads it.
pub(crate) fn numbers(dev: u64) -> String {
    format!("{}:{}", major(dev), minor(dev))
}

/// The device number a session's `dmabuf_device` event carries: A `dev_t`
/// in the byte order of the machine, which is eight bytes on Linux.
pub(crate) fn device_number(bytes: &[u8]) -> Result<u64, Fault> {
    let bytes: [u8; 8] = bytes.try_into().map_err(|_| {
        Fault::failed(format!(
            "the session's dmabuf_device is {} bytes, and a dev_t is 8",
            bytes.len()
        ))
    })?;
    Ok(u64::from_ne_bytes(bytes))
}

/// The render node for the device number `device`, among the nodes seen.
pub(crate) fn choose(device: u64, nodes: &[NodeSeen]) -> Result<NodeChosen, Fault> {
    let named = numbers(device);
    let Some(exact) = nodes.iter().find(|node| node.rdev == device) else {
        let seen: Vec<String> = nodes
            .iter()
            .map(|node| format!("{} ({})", node.path, numbers(node.rdev)))
            .collect();
        return Err(Fault::not_available(format!(
            "no node under {DRI_DIR} has the device number {named} the session named; the nodes \
             there: {}",
            if seen.is_empty() {
                "none".to_owned()
            } else {
                seen.join(", ")
            }
        )));
    };
    if exact.is_render_node() {
        return Ok(NodeChosen {
            path: exact.path.clone(),
            rdev: exact.rdev,
            how: format!("its device number, {named}, is the one the session named"),
        });
    }
    let sibling = exact.device.as_ref().and_then(|device| {
        nodes
            .iter()
            .find(|node| node.is_render_node() && node.device.as_ref() == Some(device))
    });
    match (sibling, &exact.device) {
        (Some(render), Some(device)) => Ok(NodeChosen {
            path: render.path.clone(),
            rdev: render.rdev,
            how: format!(
                "the session named {named}, which is {}, no render node; this is the render node \
                 of the same device, which sysfs links both to ({device})",
                exact.path
            ),
        }),
        _ => Err(Fault::not_available(format!(
            "the session named {named}, which is {}, no render node, and no render node under \
             {DRI_DIR} is linked by sysfs to the same device",
            exact.path
        ))),
    }
}

/// Every character device in `dir`, with its device number and where sysfs
/// links its device to. What is not a character device is passed over.
pub(crate) fn nodes_in(dir: &Path) -> Result<Vec<NodeSeen>, Fault> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let entries = std::fs::read_dir(dir).map_err(|error| {
        let said = format!("reading {}: {error}", dir.display());
        match error.kind() {
            std::io::ErrorKind::NotFound => Fault::not_available(said),
            std::io::ErrorKind::PermissionDenied => Fault::refused(said),
            _ => Fault::failed(said),
        }
    })?;
    let mut nodes: Vec<NodeSeen> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let meta = std::fs::metadata(&path).ok()?;
            meta.file_type().is_char_device().then(|| {
                let rdev = meta.rdev();
                let device =
                    std::fs::canonicalize(format!("/sys/dev/char/{}/device", numbers(rdev)))
                        .ok()
                        .map(|place| place.display().to_string());
                NodeSeen {
                    path: path.display().to_string(),
                    rdev,
                    device,
                }
            })
        })
        .collect();
    nodes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(nodes)
}

/// The render node for the device number a session named.
pub(crate) fn find(device: u64) -> Result<NodeChosen, Fault> {
    choose(device, &nodes_in(Path::new(DRI_DIR))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::FaultKind;

    /// A `dev_t` as glibc's `gnu_dev_makedev` makes one.
    fn makedev(major: u32, minor: u32) -> u64 {
        let (major, minor) = (u64::from(major), u64::from(minor));
        ((major & 0xffff_f000) << 32)
            | ((major & 0x0fff) << 8)
            | ((minor & 0xffff_ff00) << 12)
            | (minor & 0xff)
    }

    fn node(path: &str, numbers: (u32, u32), device: Option<&str>) -> NodeSeen {
        NodeSeen {
            path: path.to_owned(),
            rdev: makedev(numbers.0, numbers.1),
            device: device.map(str::to_owned),
        }
    }

    const PCI: &str = "/sys/devices/pci0000:00/0000:00:02.0";
    const OTHER: &str = "/sys/devices/pci0000:00/0000:01:00.0";

    fn two_devices() -> Vec<NodeSeen> {
        vec![
            node("/dev/dri/card0", (226, 0), Some(PCI)),
            node("/dev/dri/card1", (226, 1), Some(OTHER)),
            node("/dev/dri/renderD128", (226, 128), Some(PCI)),
            node("/dev/dri/renderD129", (226, 129), Some(OTHER)),
        ]
    }

    #[test]
    fn a_device_number_is_split_and_read_as_the_machine_writes_it() {
        for (major_number, minor_number) in [(226, 128), (226, 0), (4095, 255), (5000, 70_000)] {
            let dev = makedev(major_number, minor_number);
            assert_eq!(
                (major(dev), minor(dev)),
                (major_number, minor_number),
                "{dev:#x}"
            );
            assert_eq!(device_number(&dev.to_ne_bytes()).unwrap(), dev);
        }
        assert_eq!(numbers(makedev(226, 129)), "226:129");
        let short = device_number(&[1, 2, 3, 4]).unwrap_err();
        assert_eq!(short.kind, FaultKind::Failed);
        assert!(short.message.contains("4 bytes"), "{}", short.message);
    }

    #[test]
    fn the_render_node_is_the_one_whose_number_the_session_named() {
        let chosen = choose(makedev(226, 129), &two_devices()).unwrap();
        assert_eq!(chosen.path, "/dev/dri/renderD129");
        assert_eq!(chosen.rdev, makedev(226, 129));
        assert!(chosen.how.contains("226:129"), "{}", chosen.how);
        // The order the directory lists its nodes in decides nothing.
        let mut reversed = two_devices();
        reversed.reverse();
        assert_eq!(
            choose(makedev(226, 128), &reversed).unwrap().path,
            "/dev/dri/renderD128"
        );
    }

    #[test]
    fn a_primary_node_leads_to_the_render_node_of_its_own_device() {
        let chosen = choose(makedev(226, 1), &two_devices()).unwrap();
        assert_eq!(chosen.path, "/dev/dri/renderD129");
        assert!(chosen.how.contains("/dev/dri/card1"), "{}", chosen.how);
        assert!(chosen.how.contains(OTHER), "{}", chosen.how);

        // A primary node whose device sysfs does not say, or whose device
        // has no render node, leads nowhere.
        let unlinked = vec![
            node("/dev/dri/card0", (226, 0), None),
            node("/dev/dri/renderD128", (226, 128), Some(PCI)),
        ];
        let fault = choose(makedev(226, 0), &unlinked).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(
            fault.message.contains("/dev/dri/card0"),
            "{}",
            fault.message
        );
        let alone = vec![node("/dev/dri/card0", (226, 0), Some(PCI))];
        assert_eq!(
            choose(makedev(226, 0), &alone).unwrap_err().kind,
            FaultKind::NotAvailable
        );
    }

    #[test]
    fn a_number_no_node_has_is_not_available_and_lists_what_is_there() {
        let fault = choose(makedev(226, 130), &two_devices()).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("226:130"), "{}", fault.message);
        assert!(
            fault.message.contains("/dev/dri/renderD128 (226:128)"),
            "{}",
            fault.message
        );
        let none = choose(makedev(226, 128), &[]).unwrap_err();
        assert!(none.message.ends_with("none"), "{}", none.message);
    }

    #[test]
    fn the_number_zero_names_no_node_of_this_machine() {
        // No DRM node is the device 0:0, so this reads the machine's own
        // nodes, if any, and finds none whatever they are.
        assert!(find(0).is_err());
    }

    #[test]
    fn a_directory_is_read_for_its_character_devices_alone() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/dev/null", dir.path().join("null")).unwrap();
        std::fs::write(dir.path().join("plain"), b"not a device").unwrap();
        std::fs::create_dir(dir.path().join("by-path")).unwrap();
        let nodes = nodes_in(dir.path()).unwrap();
        assert_eq!(nodes.len(), 1, "{nodes:?}");
        // /dev/null is the character device 1:3 on every Linux machine.
        assert_eq!(numbers(nodes[0].rdev), "1:3");
        assert!(nodes[0].path.ends_with("null"));

        let missing = nodes_in(&dir.path().join("nothing")).unwrap_err();
        assert_eq!(missing.kind, FaultKind::NotAvailable);
    }
}
