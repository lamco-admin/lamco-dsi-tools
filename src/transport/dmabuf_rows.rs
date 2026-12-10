//! Rows of a DMA-BUF, copied out by the helper crate `lamco-dmabuf-read`.
//!
//! The helper is the one place with `unsafe` code, and this is the one place
//! that calls it. One reader gives it a buffer: The client of a screen
//! cast's stream, for a buffer the `PipeWire` client library left unmapped,
//! which it holds dequeued, and so open, for the length of the `process`
//! event, which is longer than the one copy a call makes. Which buffers are
//! read this way is decided by `marker_read::through_helper`. A DMA-BUF the
//! instrument allocated itself with `--buffers dmabuf` is read through
//! libgbm's own mapping instead (`gbm_buffer::Allocated::map_rows`).

use std::ops::Range;

use crate::dissect::capture::pipewire_stream::{self, RowsAt};

/// The rows of a DMA-BUF, copied out by the helper crate. `holder` is the
/// borrow of what `reported` was read from, and `at` where the rows are,
/// which may be a refusal and is then the answer for any rows.
pub(crate) fn copy_through_helper<Holder: ?Sized>(
    holder: &Holder,
    reported: lamco_dmabuf_read::Reported,
    at: &Result<RowsAt, String>,
    wanted: Range<u32>,
) -> Result<Vec<u8>, String> {
    let refused =
        |refusal: lamco_dmabuf_read::Refused| pipewire_stream::helper_refused(&refusal.to_string());
    let at = at.as_ref().map_err(Clone::clone)?;
    let plane = lamco_dmabuf_read::Plane {
        offset: at.offset,
        size: at.size,
        stride: at.stride,
        height: at.height,
    };
    lamco_dmabuf_read::with_descriptor_of(holder, reported, |lent| lent.copy_rows(&plane, wanted))
        .map_err(refused)?
        .map_err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissect::capture::marker_read;

    #[test]
    fn the_helper_is_named_in_a_reading_by_its_own_words_and_its_refusal_is_the_reason() {
        use std::os::fd::AsRawFd;

        assert_eq!(marker_read::HELPER_PATH, lamco_dmabuf_read::READ_PATH);

        let at = Ok(RowsAt {
            offset: 0,
            size: 4096,
            stride: 64,
            height: 64,
        });
        // A descriptor that is no DMA-BUF, which is what a file is: The
        // helper refuses it, and maps nothing.
        let file = tempfile::tempfile().unwrap();
        let of_file = lamco_dmabuf_read::Reported {
            raw: i64::from(file.as_raw_fd()),
            max_size: 4096,
        };
        let why = copy_through_helper(&file, of_file, &at, 0..64).unwrap_err();
        assert!(
            why.starts_with(
                "the instrument's DMA-BUF helper did not read it: the descriptor is not a DMA-BUF"
            ),
            "{why}"
        );
        // A block with no descriptor, as the helper says it.
        let holder = ();
        let none = lamco_dmabuf_read::Reported {
            raw: -1,
            max_size: 0,
        };
        assert_eq!(
            copy_through_helper(&holder, none, &at, 0..64).unwrap_err(),
            "the instrument's DMA-BUF helper did not read it: -1 is not a file descriptor"
        );
        // Rows whose place could not be said are not asked of the helper.
        let nowhere = Err("the chunk's stride is 0".to_owned());
        assert_eq!(
            copy_through_helper(&file, of_file, &nowhere, 0..64).unwrap_err(),
            "the chunk's stride is 0"
        );
    }
}
