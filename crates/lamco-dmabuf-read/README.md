# lamco-dmabuf-read

Rows of a DMA-BUF, copied out through a read-only mapping.

This is the helper crate of [lamco-dsi-tools](https://github.com/lamco-admin/lamco-dsi-tools), a
toolkit by Lamco Development that measures and diagnoses how programs see and control a Linux
desktop. The toolkit's main package forbids `unsafe` code, and a screen cast's buffer that the
PipeWire client library did not map can be read no other way than through `mmap` and `ioctl`. That
code lives here, and nowhere else in the toolkit.

## What it does

The crate has one entry and one method:

- `with_descriptor_of` takes the number a buffer's data block gives for its descriptor and the size
  that block reports. It holds the number to being an open DMA-BUF no smaller than that size, and
  lends it to a closure as a `Lent`.
- `Lent::copy_rows` holds the descriptor to naming still what it was lent as and to being as large
  as the plane, maps it read-only, copies the rows asked for between two `DMA_BUF_IOCTL_SYNC`
  calls, and unmaps.

No descriptor leaves the crate. Nothing here keeps a pixel, writes to the buffer, or duplicates or
closes a descriptor.

## What stays unchecked

The crate cannot check that the number is the descriptor of the very buffer the caller means
(another DMA-BUF of the process, large enough, would be read), that the descriptor stays open
while it is lent, or that the plane's offset and stride are where the pixels are. The crate's
documentation lists each system call it makes and why the call is sound.

## Use

The crate is written for lamco-dsi-tools and has no other user. Its surface is small on purpose
and may change with the toolkit. It runs on Linux only and depends on `rustix` alone.

## License

Licensed under either of the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)) or the
MIT license ([LICENSE-MIT](LICENSE-MIT)), at your option.
