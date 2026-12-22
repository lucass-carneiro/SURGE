# Under Wayland the swapchain keeps the design resolution, so fullscreen is not letterboxed

**Status:** Closed on 2026-12-21. Found on 2026-12-14, during Step 6 of
`docs/design/done/clip-rectangles.md`. Fixed on 2026-12-20 by `30a29ad` (§7). Every check of §8
passed. §9 lists what was not checked or not explained. None of it keeps this report open.

---

## 1. Summary

On a Wayland session, with `windowed = false`, the player did not letterbox the scene. Two
pictures were seen, on two set-ups, and both have the same cause:

- The scene drawn at the design resolution, 1:1, in the top-left corner of the screen (first
  observation, 2026-12-14).
- The scene stretched to fill the whole screen, blurred and with its aspect ratio lost (second
  observation, 2026-12-20).

On X11, on XWayland and on Windows the same build letterboxed the scene correctly.

The swapchain was created with the design resolution from `config.toml` instead of the size of the
window. On most platforms the surface overrides that with its real size. A Wayland surface does
not, so the swapchain stayed at the design resolution whatever the size of the window was. What is
then on screen depends on what the compositor does with an image that is smaller than the window.

## 2. How to reproduce

On a build from before the fix, on Linux, in a Wayland session, from the repository root:

```bash
cp config.toml config.toml.mine                      # restore it when finished
cp surge-modules/surge-mod-text/config.toml config.toml
# edit config.toml: windowed = false, and [startup_app].app_folder = "target/debug"
cargo build
RUST_LOG=info cargo run -p surge-player
```

Any module shows it. `surge-mod-text` is used here because its design resolution, 800x600, is
smaller than a common monitor and has a different aspect ratio.

**Expected**, on a 1920x1080 monitor: the scale is `min(1920/800, 1080/600) = 1.8`. The scene is
1440x1080 and centred, with a bar 240 pixels wide in the clear colour on the left and on the
right.

**Actual, first observation** (1920x1080 monitor): the scene is 800x600, at 1:1, in the top-left
corner of the screen. There are no bars and no scaling.

**Actual, second observation** (2560x1600 panel at 160% desktop scale, `surge-mod-stress`, design
resolution 500x800): the scene fills the whole screen. It is stretched 5.12 times across and 2
times down, so the sprites are wide and blurred. There are no bars.

## 3. Environment

Common to both observations. The versions were read on 2026-12-20.

- Arch Linux, KDE Plasma 6.8.4 (KWin), Wayland session.
- NVIDIA GeForce RTX 4090 Laptop GPU, driver 620.85.02.
- winit 0.30.12, which picks the Wayland backend whenever `WAYLAND_DISPLAY` is set.

First observation, 2026-12-14: monitor 1920x1080. The desktop scale was not recorded.

Second observation, 2026-12-20: laptop panel 2560x1600 at 160% desktop scale, so the fullscreen
window is 1600x1000 logical pixels and 2560x1600 physical pixels.

The cause in §4 does not depend on the compositor or on the driver. The picture on screen does
(§4, "What the compositor shows").

## 4. Cause

Before the fix, `create_swapchain` (`surge-core/src/vulkan/image.rs`) chose the swapchain extent
like this:

```rust
let extent = if surface_capabilities.current_extent.width != u32::MAX {
    surface_capabilities.current_extent
} else {
    vk::Extent2D {
        width: width.clamp(min_image_extent.width, max_image_extent.width),
        height: height.clamp(min_image_extent.height, max_image_extent.height),
    }
};
```

`width` and `height` came from its two callers, `VulkanContext::new` (`ctx_new_drop.rs`) and
`VulkanContext::recreate_swapchain` (`ctx_swpc.rs`). Both passed `config.resolution.width` and
`config.resolution.height`, which is the design resolution. Neither was given the size of the
window.

- **X11, XWayland, Windows.** The surface reports its real size in `current_extent`. The first
  branch is taken, and `width` and `height` are not used. In borderless fullscreen the swapchain
  is the size of the monitor and `letterbox` scales the scene into it.
- **Wayland.** The surface reports `current_extent` as `u32::MAX` in both directions, which means
  "the application chooses the size". The second branch is taken. The clamp does nothing, because
  the allowed range is wide. The swapchain gets the design resolution.

With a swapchain of the design resolution, `letterbox` returns the identity: no scale and no
offset. The renderer draws correctly into an image of the design resolution, and the compositor
is left to fit that image into a larger window.

Three things support this:

1. `vulkaninfo`, on the machine of §3, on 2026-12-20, reports for the `VK_KHR_wayland_surface`
   surface a `currentExtent` of 4294967295 x 4294967295, a `minImageExtent` of 1 x 1 and a
   `maxImageExtent` of 16384 x 16384. For the X11 surfaces it reports the size of its own window.
2. The same build, started with `WAYLAND_DISPLAY` unset so that winit uses X11 through XWayland,
   letterboxes correctly. This was checked by eye on 2026-12-20 (run B of the clip-rectangle plan),
   and the log of that run lists `VK_KHR_xlib_surface`.
3. A run on 2026-12-20, with a temporary log line in `create_swapchain`, under Wayland, with
   `windowed = false` and a design resolution of 500x800. The surface capabilities were those of
   item 1. The window was 2560x1600. The swapchain was created at 500x800, at start-up and again
   on the rebuild that the first `Resized` event requests.

The second branch had passed the design resolution since the swapchain code was first written.
`5f37add` added the first branch, which made X11 and Windows follow the surface. It left the
`u32::MAX` case as it was.

### What the compositor shows

winit's Wayland backend attaches a `wp_viewport` to the window's surface when the compositor
offers both `wp_fractional_scale_manager_v1` and `wp_viewporter`. KWin offers both. On every
configure, winit sets the destination of the viewport to the logical size of the window. The
compositor then scales whatever image the surface has to that size. That is the stretch of the
second observation.

The 1:1 picture of the first observation was not reproduced. From winit's code a stretch is
expected at a 100% desktop scale too, so that picture is not explained. A swapchain of the design
resolution is wrong in both cases, and the fix does not depend on which picture the compositor
gives.

## 5. What was affected

Observed:

- **Fullscreen under Wayland.** The scene was not letterboxed (§2).
- **A swapchain rebuild changed nothing under Wayland.** The `Resized` handler in
  `surge-player/src/lib.rs` requested a rebuild when the window size changed, and
  `recreate_swapchain` passed the design resolution again (§4, item 3).
- **Windowed mode at a desktop scale other than 100%, by at most one pixel.** winit converts the
  requested size to logical pixels with the scale of the window, rounds, and converts back. At
  160%, a request of 500x800 gives a window of 501x800 physical pixels, and a request of 800x600
  gives 800x600. A 500x800 swapchain in a 501x800 window is stretched by one pixel across. The
  window is not scaled by the desktop, which an earlier version of this report supposed.
- **A second swapchain at start-up.** `last_window_size` started as the design resolution, so the
  first `Resized` event of a fullscreen window always differed from it. The swapchain and both
  databases were then built a second time, right after start-up.
- **The README was wrong for Wayland.** It says the renderers project the design resolution onto
  the swapchain with letterboxing, "so the aspect ratio is preserved whatever the real surface
  size is". Under Wayland the swapchain never had the real surface size.

Inferred from the code, not checked at a window:

- **The cursor mapping, when the picture is stretched.** winit reports the cursor in physical
  pixels of the window. `window_to_design` maps through the swapchain extent, which was the
  design resolution, so the mapping was the identity. A cursor at the right edge of a 2560 pixel
  window was then reported at 2560 in a design 500 wide. With the 1:1 picture of the first
  observation, the identity is correct, and the cursor hits what is drawn.
- **Staged release binaries.** They link the same player code, so they behaved the same.

Not affected:

- **X11, XWayland and Windows**, for the reason in §4.
- **Windowed mode under Wayland, when the window has the design resolution.** The swapchain then
  matched the window. Run A of the clip-rectangle plan was a windowed run in a Wayland session,
  and its cuts sat exactly against the frames.

## 6. Workaround

Only needed on a build from before the fix. Start the player through XWayland by unsetting
`WAYLAND_DISPLAY`. winit then falls back to X11, which needs `DISPLAY` to be set:

```bash
env -u WAYLAND_DISPLAY RUST_LOG=info cargo run -p surge-player
```

The same works for a staged release binary. `WINIT_UNIX_BACKEND=x11` does not work: winit removed
that variable in 0.29.

## 7. Fix

The swapchain is given the size of the window, and `config.resolution` is used only as the design
resolution.

- `swapchain_extent` (`image.rs`) is a new pure function of the surface capabilities and the size
  of the window. A surface that reports its size is still followed. For the `u32::MAX` case it
  returns the size of the window, held to the allowed range. `create_swapchain` calls it, and now
  logs the extent it creates.
- `VulkanContext::new` passes `window.inner_size()`. `VulkanContext::recreate_swapchain` takes the
  size of the window as a new argument, and the player passes `last_window_size`.
- The player sets `last_window_size` from `window.inner_size()` when it creates the window. A
  first `Resized` event with that same size no longer requests a rebuild.
- The comment in the `Resized` handler is corrected. The README sentence is true again and was not
  changed.

The three points that were open:

- **The size at start-up.** It is not a problem. winit's Wayland `create_window` waits for the
  first configure from the compositor before it returns. `inner_size()` was already 2560x1600 for
  a fullscreen window, and 501x800 for a windowed request of 500x800, when the Vulkan context was
  created. The first swapchain has the right size.
- **A size of zero.** `swapchain_extent` never returns a zero in either direction. The `Resized`
  handler still does not store a size with no area.
- **A test.** `image_tests.rs` covers `swapchain_extent`: a reported size wins over the window, a
  surface with no size takes the size of the window, the size is held to the allowed range, the
  result is never zero, and a surface that reports a minimum above its maximum does not panic.
  The one test that was written inside `image.rs` moved to that file.

## 8. Verification

### Runs made on 2026-12-20

On the machine of §3, 2560x1600 panel at 160% desktop scale, dev mode, with
`--features validation_layers`. Each run lasted about 7 seconds and was automated. Nobody
watched the window: the pictures were read from one screenshot per run, and the rest from the
log.

- **Wayland, `surge-mod-text`, `windowed = false`.** One swapchain, 2560x1600, created at start-up.
  No rebuild. The scene is letterboxed and sharp. Its drawn content spans x 269 to 2292 and
  y 88 to 1554 on the screenshot.
- **XWayland, same configuration** (§6). The drawn content spans the same pixels as in the
  Wayland run. The first swapchain is 800x600 and is rebuilt at 2560x1600, twice. A build from
  before the fix logs the same sequence of rebuilds, so this is unchanged.
- **Wayland, `surge-mod-text`, windowed.** One swapchain, 800x600. The window looks as before.
- **Wayland, `surge-mod-stress`, `windowed = false`** (design 500x800). One swapchain, 2560x1600.
  The drawn content spans x 790 to 1779, inside the centred 1000x1600 rectangle that `letterbox`
  gives for this window (x 780 to 1780).
- **No run logged a `Vulkan warning` or a `Vulkan error`.**
- `cargo test --workspace` and `cargo clippy --workspace` pass.

### Checks

All passed by 2026-12-21. The first two were made by a person at the window. The other three rest
on the runs above.

On a Wayland session, without the workaround:

- [x] At 100% desktop scale, `surge-mod-text` with `windowed = false` on a 1920x1080 monitor is
      letterboxed: scene 1440x1080, centred, bars of 240 pixels on the left and on the right. The
      pixel table of check B.3 in `docs/design/done/clip-rectangles.md` holds.
- [x] `surge-mod-2048` with `windowed = false`: the button reacts to a click on the button as
      drawn, and not at an offset. This checks the cursor mapping at a scale other than 1.
- [x] The first frames after start-up are already at the right size. The log shows one swapchain,
      created at the size of the window (runs above).
- [x] Windowed mode looks as before (runs above, one screenshot).
- [x] No validation message, with `--features validation_layers` (runs above).

And through XWayland, with the workaround of §6, the fullscreen run looks as before the fix. The
runs above support this. It was not compared by eye.

## 9. Left as it is

The report was closed with these points known. None of them is a reason to keep it open.

- **The 1:1 picture of the first observation.** It was never reproduced, and it is not explained
  (§4). It belongs to a build from before the fix. With the fix, a 1920x1080 monitor at 100%
  desktop scale letterboxes correctly (§8, first check).
- **Fullscreen through XWayland, by eye.** It was not looked at after the fix. The screenshot of
  the automated run has its drawn content on the same pixels as the Wayland run (§8).
- **Windowed mode in a window one pixel wider than the design** (§5, the 501x800 window at 160%).
  It was not looked at after the fix. From the code: the swapchain is now 501x800, `letterbox`
  gives a scale of 1 and no offset, so the scene is drawn 1:1 from the left edge and the last
  column of the window shows the clear colour.
- **Staged release binaries.** None was run after the fix. They link the same player code.
- **The extra rebuild through XWayland** that the runs of §8 show. It is not caused by this bug or
  by its fix. It has its own report, closed on 2026-12-21:
  `docs/bugs/done/xwayland-suboptimal-rebuild.md`.
