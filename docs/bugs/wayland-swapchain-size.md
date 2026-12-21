# Under Wayland the swapchain keeps the design resolution, so fullscreen is not letterboxed

**Status:** Open. Found on 2026-12-14, during Step 6 of `docs/design/done/clip-rectangles.md`. Not
fixed as of `86be451`.

---

## 1. Summary

On a Wayland session, with `windowed = false`, the player does not scale the scene to the screen.
The scene is drawn at the design resolution, 1:1, in the top-left corner of the fullscreen window.
On X11, on XWayland and on Windows the same build letterboxes the scene correctly.

The swapchain is created with the design resolution from `config.toml` instead of the size of the
window. On most platforms the surface overrides that with its real size. A Wayland surface does
not, so the swapchain stays at the design resolution whatever the size of the window is.

## 2. How to reproduce

On Linux, in a Wayland session, from the repository root:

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

**Actual:** the scene is 800x600, at 1:1, in the top-left corner of the screen. There are no
bars and no scaling.

## 3. Environment

Where it was observed. The versions were read on 2026-12-20. The desktop scale during the
observation was not recorded.

- Arch Linux, KDE Plasma 6.8.4 (KWin), Wayland session.
- NVIDIA GeForce RTX 4090 Laptop GPU, driver 620.85.02.
- Monitor 1920x1080.
- winit 0.30.12, which picks the Wayland backend whenever `WAYLAND_DISPLAY` is set.

The cause in §4 does not depend on the compositor or on the driver. What the compositor does with
a buffer smaller than the fullscreen window may differ. KWin puts it in the top-left corner.

## 4. Cause

`create_swapchain` (`surge-core/src/vulkan/image.rs`) chooses the swapchain extent like this:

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

`width` and `height` come from its two callers, `VulkanContext::new` (`ctx_new_drop.rs`) and
`VulkanContext::recreate_swapchain` (`ctx_swpc.rs`). Both pass `config.resolution.width` and
`config.resolution.height`, which is the design resolution. Neither is given the size of the
window.

- **X11, XWayland, Windows.** The surface reports its real size in `current_extent`. The first
  branch is taken, and `width` and `height` are not used. In borderless fullscreen the swapchain
  is the size of the monitor and `letterbox` scales the scene into it.
- **Wayland.** The surface reports `current_extent` as `u32::MAX` in both directions, which means
  "the application chooses the size". The second branch is taken. The clamp does nothing, because
  the allowed range is wide. The swapchain gets the design resolution.

With an 800x600 swapchain and an 800x600 design resolution, `letterbox` returns the identity: no
scale and no offset. The renderer draws correctly into an 800x600 image, and the compositor shows
that image unscaled in a 1920x1080 window.

Three things support this:

1. `vulkaninfo`, on the machine of §3, on 2026-12-20, reports for the `VK_KHR_wayland_surface`
   surface a `currentExtent` of 4294967295 x 4294967295, a `minImageExtent` of 1 x 1 and a
   `maxImageExtent` of 16384 x 16384. For the X11 surfaces it reports the size of its own window.
2. The same build, started with `WAYLAND_DISPLAY` unset so that winit uses X11 through XWayland,
   letterboxes correctly. This was checked by eye on 2026-12-20 (run B of the clip-rectangle plan),
   and the log of that run lists `VK_KHR_xlib_surface`.
3. The code above. No Wayland run has logged the swapchain extent, so the 800x600 swapchain itself
   is inferred from the code and from what is on screen, not read from a log.

The second branch has passed the design resolution since the swapchain code was first written.
`5f37add` added the first branch, which made X11 and Windows follow the surface. It left the
`u32::MAX` case as it was.

## 5. What is affected

Observed:

- **Fullscreen under Wayland.** The scene is not scaled and not centred (§2).
- **The README is wrong for Wayland.** It says the renderers project the design resolution onto
  the swapchain with letterboxing, "so the aspect ratio is preserved whatever the real surface
  size is". Under Wayland the swapchain never has the real surface size.

Inferred from the code, not checked at a window:

- **A swapchain rebuild changes nothing under Wayland.** The `Resized` handler in
  `surge-player/src/lib.rs` sets `recreate_swapchain` when the window size changes.
  `recreate_swapchain` then passes the design resolution again and gets the same extent. The
  comment in that handler says `create_swapchain` clamps the design resolution "to whatever the
  surface capabilities actually allow". Under Wayland the capabilities allow anything from 1 to
  16384, so the clamp does not bring the extent to the size of the window.
- **Staged release binaries.** They link the same player code, so they should behave the same.
- **Windowed mode at a desktop scale other than 100%.** The window is requested with a physical
  size equal to the design resolution. If the compositor gives it a different physical size, the
  swapchain will again not match the window. The first screenshot in Step 6 of the clip-rectangle
  plan "was scaled by the desktop", which fits this, but it was not looked into.

Not affected:

- **X11, XWayland and Windows**, for the reason in §4.
- **Windowed mode under Wayland, when the window has the design resolution.** The swapchain then
  matches the window. Run A of the clip-rectangle plan was a windowed run in a Wayland session,
  and its cuts sat exactly against the frames.
- **The cursor mapping, probably.** `window_to_design` maps through the swapchain extent. With
  the extent equal to the design resolution the mapping is the identity, and the picture is also
  drawn 1:1 from the top-left corner of the window. So the cursor should still hit what is drawn.
  This was not checked.

## 6. Workaround

Start the player through XWayland by unsetting `WAYLAND_DISPLAY`. winit then falls back to X11,
which needs `DISPLAY` to be set:

```bash
env -u WAYLAND_DISPLAY RUST_LOG=info cargo run -p surge-player
```

The same works for a staged release binary. `WINIT_UNIX_BACKEND=x11` does not work: winit removed
that variable in 0.29.

## 7. Proposed fix

Give the swapchain the size of the window, and use `config.resolution` only as the design
resolution.

- `VulkanContext::new` and `VulkanContext::recreate_swapchain` take the window's physical inner
  size and pass it to `create_swapchain` as `width` and `height`. The player has it: `new` is
  given the `Window`, and the `Resized` handler keeps the latest size in `last_window_size`.
- `create_swapchain` keeps both branches. A surface that reports its size is still followed. The
  requested size is used only for the `u32::MAX` case, and is now the size of the window.
- The comment in the `Resized` handler is corrected, and the README sentence becomes true again.

Points to settle when it is implemented:

- **The size at start-up.** Under Wayland the window may still have the requested size when the
  Vulkan context is created, and get the fullscreen size from the compositor a moment later, as a
  `Resized` event. The handler already requests a rebuild when the size changes. So the first
  swapchain may be 800x600 and the rebuilt one 1920x1080. This needs to be confirmed in a run. If
  the first frames show at the wrong size, the context should be created after the first size is
  known.
- **A size of zero.** The `Resized` handler already pauses rendering for a window with no area and
  does not request a rebuild. The new argument must not reach `create_swapchain` as zero.
- **A test.** The choice of the extent can move into a pure function of `current_extent`,
  `min_image_extent`, `max_image_extent` and the requested size. It can then be tested without a
  GPU, like the other helpers: a reported size wins over the request, and `u32::MAX` gives the
  request clamped to the allowed range.

## 8. How to verify the fix

On a Wayland session, without the workaround, at 100% desktop scale:

- [ ] `surge-mod-text` with `windowed = false` on a 1920x1080 monitor is letterboxed: scene
      1440x1080, centred, bars of 240 pixels on the left and on the right. The pixel table of
      check B.3 in `docs/design/done/clip-rectangles.md` holds.
- [ ] `surge-mod-2048` with `windowed = false`: the button reacts to a click on the button as
      drawn, and not at an offset. This checks the cursor mapping at a scale other than 1.
- [ ] The first frames after start-up are already at the right size, or the wrong size shows for
      no more than a moment (§7, the size at start-up).
- [ ] Windowed mode looks as before.
- [ ] No validation message, with `--features validation_layers`.

And through XWayland, with the workaround of §6, the fullscreen run looks as before the fix.
