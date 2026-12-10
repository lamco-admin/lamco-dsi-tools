//! What a buffer the instrument makes for a Wayland capture protocol is, as
//! the records of the two protocols say it.
//!
//! The instrument allocates the buffer a frame is copied into, so which kind
//! it is belongs in the capture: A frame copied into shared memory and one
//! rendered into a buffer of the graphics driver are not one measurement. The
//! record of a buffer that is made (`create_buffer`) and the record of each
//! request a buffer is attached with carry the member `buffer_kind`. What
//! else a `create_buffer` holds is what is known of a buffer of that kind,
//! and a member a kind does not have is left out, never filled in.
//!
//! The kind is also what `--buffers` asks for. Every build takes both values,
//! so that the help is the same in each; a build without the `dmabuf` feature
//! ends a command asked for `dmabuf` as not available ([`NO_GBM`]).

use crate::record::Native;

/// The member that names the kind, on every record that has it.
pub(crate) const MEMBER: &str = "buffer_kind";

/// The kinds of buffer the instrument makes.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum BufferKind {
    /// A buffer of a `wl_shm` pool over a file of the instrument's own
    #[default]
    Shm,
    /// A DMA-BUF the instrument allocates through libgbm on the render node the session names, handed over through `zwp_linux_dmabuf_v1`
    Dmabuf,
}

impl BufferKind {
    /// The kind as a capture names it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Shm => "shm",
            Self::Dmabuf => "dmabuf",
        }
    }

    /// The member of a record that names this kind.
    pub(crate) fn field(self) -> (String, Native) {
        (MEMBER.to_owned(), Native::Str(self.name().to_owned()))
    }
}

/// Why a build without the `dmabuf` feature makes no DMA-BUF.
#[cfg_attr(
    feature = "dmabuf",
    expect(
        dead_code,
        reason = "said by a build that makes no DMA-BUF; one with the feature makes them"
    )
)]
pub(crate) const NO_GBM: &str = "`--buffers dmabuf` is not available in this build: It allocates \
                                 its buffers through libgbm, which is the `dmabuf` cargo feature \
                                 and links libgbm. The feature is in `full` and not in `portable`";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_is_named_as_the_command_line_takes_it() {
        use clap::ValueEnum;
        for kind in BufferKind::value_variants() {
            let value = kind.to_possible_value().unwrap();
            assert_eq!(value.get_name(), kind.name());
        }
        assert_eq!(BufferKind::default(), BufferKind::Shm);
    }
}
