# Video in the scene

## The choice

```
mpv (OpenGL render API, VA-API)  ->  ring of GBM buffers  ->  dma-buf + fence  ->  GPUI scene (wgpu)
```

The film is a primitive of the GPUI scene, between the background and the interface. Its rectangle, crop and corner radius come from the same springs, in the same frame, as everything else.

The alternative is a Wayland subsurface below the window. It costs less per frame and is the way to HDR, but the compositor applies its position separately from the window's content, so a moving film can lag behind the interface by a frame. Here the film moves all the time, so the scene wins.

Known limits: 8-bit SDR output, and the window is redrawn for each frame of the film.

## The patch to GPUI

GPUI 0.3.0 has `Window::paint_surface` for macOS only. `vendor/` holds `gpui`, `gpui_renderer_wgpu` and `gpui_platform_linux` as published on crates.io, first untouched, then with what Bunker adds:

- dma-buf surfaces on Linux, imported through Vulkan with modifiers, Vulkan linear or EGL, with a cache, acquire fences and a check of the layout against the size of the buffer;
- crop, corner radii and opacity for these surfaces;
- the few other changes listed in [THIRD_PARTY.md](../THIRD_PARTY.md).

Every other GPUI crate comes from crates.io. The diff is kept small enough to be redone on the next release.

An imported image starts in the `UNDEFINED` layout, without an acquire barrier from outside the queue. Mesa takes this well on Intel and AMD. The Vulkan specification does not promise it, and it has not been tried on NVIDIA.

## The producer

`crates/player/src/dmabuf`. Points that cost time:

- Create the producer before loading a file.
- Pass the render node to mpv with `MPV_RENDER_PARAM_DRM_DISPLAY_V2`, through `libmpv2-sys`. Without it VA-API falls back to software without a word. Always check `hwdec-current`.
- Give the decoder its own opening of the render node. Sharing one with Mesa ended some films in a crash of the driver.
- Use GPUI's own render node, and importable modifiers when it reports them.
- mpv renders at the size shown on screen. During a spring the size changes every frame: do not resize the buffers then. Render at the larger of the start and end sizes, let GPUI scale, and resize once the spring has settled.
- Buffers are leased: the producer never writes one that the graphics card still reads.

## One decoder at a time

- Only one thread draws in a process: two of them crash inside Mesa's Intel driver. The multiview has one mpv core per channel, and they all draw on the thread of one `Studio`, in turn, in the same GL context. That thread waits for the time of no picture, so these cores have `video-timing-offset=0`. Each has its own opening of the render node for its decoder.
- Everywhere else, one mpv core draws the picture. When the focus moves to another title, the last buffer of the old film stays as a still image, the backdrop of the new one fades in, then the new film loads.
- The film that runs behind a page is a preview. Pressing play starts the film where it was left, not where the preview is.
- Scene images for local files come from a second, short-lived decoder with a low priority.

## Versions of mpv and FFmpeg

Debian 13 has mpv 0.40, Arch has 0.42 or later. Bunker uses only what 0.40 offers, or checks the version at run time.

Another quality comes from Silo as HLS in fMP4. FFmpeg 7.1.6, the one of Debian 13, cannot seek in such a stream past its first segment, and no option of the demuxer gets around it. FFmpeg 9.1 seeks to the exact image.

`BUNKER_MPV_LOG=<file>` writes the log of mpv, in a debug build. It holds signed addresses: delete it afterwards.

## HDR

There is none today. It would go through a surface of its own (`wp_color_management_v1`), because GPUI composes in 8-bit SDR: only for full screen or a still picture, back to the scene when it moves. The Vulkan render API it needs is in [mpv PR 18952](https://github.com/mpv-player/mpv/pull/18952).
