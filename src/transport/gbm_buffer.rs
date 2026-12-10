//! A DMA-BUF the instrument allocates through libgbm, for a frame of
//! ext-image-copy-capture-v1 to be copied into.
//!
//! The device is made on the render node the capture session named
//! (`render_node`), and a buffer is allocated with exactly the modifiers the
//! session offered for its format. The library picks one of them, and which
//! is read back from the buffer and recorded. Each plane is exported as a
//! descriptor of its own, with its offset and stride, which is what
//! `zwp_linux_dmabuf_v1` takes. The buffer object keeps the memory alive for
//! as long as it is held, and its pixels are read back through libgbm's own
//! read-only mapping (`gbm_bo_map`), which gives a linear view of the buffer
//! whatever its modifier. A driver whose buffers live elsewhere than in the
//! guest's memory, as virgl's do on virtio-gpu, has the mapping transfer
//! them back, which a raw `mmap` of the descriptor does not.
//!
//! Every call here is a safe one of the `gbm` crate. A refusal is a
//! [`Fault`], whose kind says what happened: A node that could not be opened
//! for want of rights is refused, a format libgbm's bindings do not name is
//! not available, and an allocation or an export libgbm did not make failed.

use std::fs::File;
use std::ops::Range;
use std::os::fd::OwnedFd;

use gbm::{BufferObject, BufferObjectFlags, Device, Format, Modifier};

use super::render_node::NodeChosen;
use crate::dissect::capture::dmabuf_buffer::fourcc_code;
use crate::dissect::capture::drm_modifier;
use crate::dissect::capture::marker_read::Rows;
use crate::transport::Fault;

/// A libgbm device on a render node.
pub(crate) struct Allocator {
    device: Device<File>,
    pub node: NodeChosen,
    /// The name of libgbm's backend for the device, as it gives it.
    pub backend: String,
}

/// One plane of a buffer, exported.
#[derive(Debug)]
pub(crate) struct PlaneMade {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

/// A buffer libgbm allocated, with its planes exported.
pub(crate) struct Allocated {
    /// Held so that the memory lives as long as the buffer is used, and
    /// mapped to read its pixels.
    buffer: BufferObject<()>,
    pub planes: Vec<PlaneMade>,
    /// The modifier the buffer is handed to the compositor with: The one
    /// libgbm chose among those it was given, or `INVALID` for a buffer
    /// allocated with no modifier, whose layout is the driver's own.
    pub modifier: u64,
    /// How the buffer was asked for.
    pub asked_with: AllocatedWith,
    /// What libgbm says of the buffer's modifier where it was allocated with
    /// none, which is not what the compositor is told.
    pub modifier_libgbm_reported: Option<u64>,
}

/// How libgbm was asked for a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AllocatedWith {
    /// `gbm_bo_create_with_modifiers`, given the modifiers the compositor
    /// offered.
    Modifiers,
    /// `gbm_bo_create`, with no modifier, because the compositor offered the
    /// implicit one alone. Mesa refuses a list that holds that modifier and
    /// no other, and a client that is offered only it allocates this way.
    Implicit,
}

impl AllocatedWith {
    /// The value of the record's `allocated_with`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Modifiers => "modifiers",
            Self::Implicit => "implicit",
        }
    }

    /// How a buffer is asked for when these modifiers are offered: With no
    /// modifier when the implicit one is all there is.
    pub(crate) fn for_offered(modifiers: &[u64]) -> Self {
        if !modifiers.is_empty() && modifiers.iter().all(|&m| m == drm_modifier::INVALID) {
            Self::Implicit
        } else {
            Self::Modifiers
        }
    }
}

impl Allocator {
    /// Open the node read and write, as libgbm needs, and make a device on it.
    pub(crate) fn open(node: NodeChosen) -> Result<Self, Fault> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&node.path)
            .map_err(|error| {
                let said = format!("opening the render node {}: {error}", node.path);
                match error.kind() {
                    std::io::ErrorKind::PermissionDenied => Fault::refused(said),
                    std::io::ErrorKind::NotFound => Fault::not_available(said),
                    _ => Fault::failed(said),
                }
            })?;
        let device = Device::new(file).map_err(|error| {
            Fault::failed(format!(
                "libgbm made no device on the render node {}: {error}",
                node.path
            ))
        })?;
        let backend = device.backend_name().to_owned();
        Ok(Self {
            device,
            node,
            backend,
        })
    }

    /// Allocate a buffer of `width` by `height` in `fourcc`, with the
    /// modifiers given and no other, and export its planes.
    pub(crate) fn allocate(
        &self,
        width: u32,
        height: u32,
        fourcc: u32,
        modifiers: &[u64],
    ) -> Result<Allocated, Fault> {
        let format = Format::try_from(fourcc).map_err(|_| {
            Fault::not_available(format!(
                "libgbm's bindings do not name the format {} ({fourcc:#010x})",
                fourcc_code(fourcc)
            ))
        })?;
        let allocated_with = AllocatedWith::for_offered(modifiers);
        let made = match allocated_with {
            AllocatedWith::Modifiers => self.device.create_buffer_object_with_modifiers::<()>(
                width,
                height,
                format,
                modifiers.iter().copied().map(Modifier::from),
            ),
            // The compositor renders into the buffer, so it is asked for as
            // a buffer to render to.
            AllocatedWith::Implicit => self.device.create_buffer_object::<()>(
                width,
                height,
                format,
                BufferObjectFlags::RENDERING,
            ),
        };
        let buffer = made.map_err(|error| {
            Fault::failed(format!(
                "libgbm allocated no buffer of {width} by {height} in {} {}: {error}",
                fourcc_code(fourcc),
                match allocated_with {
                    AllocatedWith::Implicit => "with no modifier, the compositor having \
                                                    offered only the implicit one"
                        .to_owned(),
                    AllocatedWith::Modifiers => format!(
                        "with the modifiers {}",
                        modifiers
                            .iter()
                            .map(|modifier| format!("{modifier:#x}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                }
            ))
        })?;
        let count = i32::try_from(buffer.plane_count())
            .map_err(|_| Fault::failed("libgbm gave the buffer more planes than it can number"))?;
        let planes = (0..count)
            .map(|index| {
                let fd = buffer.fd_for_plane(index).map_err(|_| {
                    Fault::failed(format!(
                        "libgbm exported no descriptor for plane {index} of the buffer"
                    ))
                })?;
                Ok(PlaneMade {
                    fd,
                    offset: buffer.offset(index),
                    stride: buffer.stride_for_plane(index),
                })
            })
            .collect::<Result<Vec<_>, Fault>>()?;
        if planes.is_empty() {
            return Err(Fault::failed("libgbm gave the buffer no plane"));
        }
        let reported = u64::from(buffer.modifier());
        let (modifier, modifier_libgbm_reported) = match allocated_with {
            AllocatedWith::Modifiers => (reported, None),
            AllocatedWith::Implicit => (drm_modifier::INVALID, Some(reported)),
        };
        Ok(Allocated {
            buffer,
            planes,
            modifier,
            asked_with: allocated_with,
            modifier_libgbm_reported,
        })
    }
}

impl Allocated {
    /// The rows `wanted` of the buffer, `width` pixels wide, read through
    /// libgbm's own mapping for reading (`gbm_bo_map` with
    /// `GBM_BO_TRANSFER_READ`, through the `gbm` crate's safe `map`) and
    /// copied out before it is unmapped, with the stride the mapping gave,
    /// which need not be the plane's. What libgbm refused is the reason.
    pub(crate) fn map_rows(&self, width: u32, wanted: Range<u32>) -> Result<Rows, String> {
        let height = wanted.end.saturating_sub(wanted.start);
        self.buffer
            .map(0, wanted.start, width, height, |mapped| Rows {
                bytes: mapped.buffer().to_vec(),
                stride: mapped.stride(),
            })
            .map_err(|error| {
                format!(
                    "libgbm did not map rows {} to {} of the buffer for reading (gbm_bo_map): \
                     {error}",
                    wanted.start, wanted.end
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::AllocatedWith;
    use crate::dissect::capture::drm_modifier::{INVALID, LINEAR};

    #[test]
    fn the_implicit_modifier_alone_is_allocated_with_no_modifier() {
        assert_eq!(
            AllocatedWith::for_offered(&[INVALID]),
            AllocatedWith::Implicit
        );
        assert_eq!(
            AllocatedWith::for_offered(&[INVALID, INVALID]),
            AllocatedWith::Implicit
        );
        assert_eq!(AllocatedWith::Implicit.name(), "implicit");
    }

    #[test]
    fn any_explicit_modifier_is_allocated_with_the_modifiers_offered() {
        assert_eq!(
            AllocatedWith::for_offered(&[LINEAR]),
            AllocatedWith::Modifiers
        );
        assert_eq!(
            AllocatedWith::for_offered(&[LINEAR, INVALID]),
            AllocatedWith::Modifiers
        );
        assert_eq!(AllocatedWith::for_offered(&[]), AllocatedWith::Modifiers);
        assert_eq!(AllocatedWith::Modifiers.name(), "modifiers");
    }
}
