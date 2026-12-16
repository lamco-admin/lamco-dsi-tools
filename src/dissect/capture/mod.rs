//! Screen capture: The Wayland capture protocols, the portal route, and the
//! `PipeWire` graph that carries capture on the desktops that go through the
//! portal.

//! Two Wayland protocols copy frames into a client's buffer, and each has a
//! dissector: `ext_image_copy` and `wlr_screencopy`. GNOME and KDE offer
//! neither and capture through the `ScreenCast` portal and a `PipeWire`
//! stream, which is `portal_screencast`. `route` picks among the three for
//! the `capture` commands, and `outputs` is what the two Wayland ones share,
//! as is `buffer_kind`, the kind of buffer the instrument made for a frame.
//! `dmabuf_buffer` is the pure half of a DMA-BUF the instrument makes for
//! ext-image-copy-capture with `--buffers dmabuf`: The format and modifiers
//! it is made with, and what its records hold. Its allocation is
//! `transport::gbm_buffer`, which links libgbm and is built only with the
//! `dmabuf` feature, and its render node is `transport::render_node`.
//! `marker_read` is what all three do with a buffer's pixels when they are
//! asked to with `--read-markers`, and all they keep of them. `output_watch`
//! is the Wayland client the portal route runs beside a session that asked
//! for a virtual monitor: It records the `wl_output` globals that come and
//! go while the session lives.
//!
//! `pipewire_stream`, `spa_pod`, `stream_offer` and `drm_modifier` are the
//! pure half of reading the portal's stream: What a stream's events and
//! buffers are as records, its parameters parsed from their bytes, the
//! parameters the instrument sends, and the DRM format modifiers among them,
//! which `--modifiers` chooses. The client that feeds them is
//! `transport::screen_cast_stream`, which links libpipewire and is built only
//! with the `pipewire` feature. Without it nothing outside the tests calls
//! them.

#[cfg(feature = "capture")]
pub(crate) mod buffer_kind;
#[cfg(feature = "capture")]
#[cfg_attr(
    not(any(test, feature = "dmabuf")),
    expect(
        dead_code,
        reason = "all but the choice of a shared-memory format is the pure half of a DMA-BUF the \
                  instrument allocates, which is in a build only with the dmabuf feature"
    )
)]
pub(crate) mod dmabuf_buffer;
#[cfg(feature = "capture")]
#[cfg_attr(
    not(any(test, feature = "pipewire")),
    expect(
        dead_code,
        reason = "all but the option's own type is used by the records and the offer of a \
                  PipeWire stream, whose client is in a build only with the pipewire feature"
    )
)]
pub(crate) mod drm_modifier;
#[cfg(feature = "capture")]
pub(crate) mod ext_image_copy;
#[cfg(feature = "capture")]
pub(crate) mod marker_read;
#[cfg(feature = "capture")]
pub(crate) mod output_watch;
#[cfg(feature = "capture")]
pub(crate) mod outputs;
pub(crate) mod pipewire_graph;
pub(crate) mod pipewire_profiler;
#[cfg(feature = "capture")]
#[cfg_attr(
    not(any(test, feature = "pipewire")),
    expect(
        dead_code,
        reason = "the records of a PipeWire stream; the client that produces them links \
                  libpipewire and is in a build only with the pipewire feature"
    )
)]
pub(crate) mod pipewire_stream;
#[cfg(feature = "capture")]
pub(crate) mod pixel_formats;
#[cfg(feature = "capture")]
pub(crate) mod portal_screencast;
#[cfg(feature = "capture")]
pub(crate) mod route;
#[cfg(feature = "capture")]
pub(crate) mod spa_pod;
#[cfg(all(feature = "capture", any(test, feature = "pipewire")))]
pub(crate) mod stream_offer;
#[cfg(feature = "capture")]
pub(crate) mod wlr_screencopy;
