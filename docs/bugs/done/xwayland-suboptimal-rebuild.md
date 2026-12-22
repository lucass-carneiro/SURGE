# Under XWayland the swapchain is rebuilt once more right after start-up, at the same size

**Status:** Closed on 2026-12-21. Found on 2026-12-20, during the verification of
`docs/bugs/done/wayland-swapchain-size.md`. Present at `30a29ad`. Fixed on 2026-12-21 (§7). Every
check of §8 passed. §9 lists what was not checked or not explained. None of it keeps this report
open.

---

## 1. Summary

When the player runs through XWayland, it rebuilds the swapchain on its third frame. The new
swapchain has the same size as the one it replaces. Both databases are built again, and the
module's `on_swapchain_recreate` is called once more. This happens windowed and with
`windowed = false`, once per run.

The third call to `vkQueuePresentKHR` returns `VK_SUBOPTIMAL_KHR`, and the player rebuilds the
swapchain whenever a present is suboptimal. Why the driver returns it is not known.

The picture is correct before and after. The cost is one frame of about 12 to 18 ms in a debug
build, and one module callback that nothing needed.

## 2. How to reproduce

On Linux, in a Wayland session, from the repository root:

```bash
cp config.toml config.toml.mine                      # restore it when finished
cp surge-modules/surge-mod-text/config.toml config.toml
# edit config.toml: [startup_app].app_folder = "target/debug"
cargo build
env -u WAYLAND_DISPLAY RUST_LOG=info cargo run -p surge-player 2>&1 | grep -i swapchain
```

With `WAYLAND_DISPLAY` unset, winit uses X11 through XWayland. Any module shows it.

**Expected:** one swapchain.

```
Creating 800x600 swapchain
```

**Actual:** two, of the same size.

```
Creating 800x600 swapchain
Recreating swapchain
Creating 800x600 swapchain
```

With `windowed = false` there are three: the first at the design resolution, then one at the size
of the screen, which is expected, and then the extra one at the same size.

```
Creating 800x600 swapchain
Recreating swapchain
Creating 2560x1600 swapchain
Recreating swapchain
Creating 2560x1600 swapchain
```

## 3. Environment

Where it was observed, on 2026-12-20.

- Arch Linux, KDE Plasma 6.8.4 (KWin), Wayland session, the player started through XWayland.
- NVIDIA GeForce RTX 4090 Laptop GPU, driver 620.85.02.
- Laptop panel 2560x1600 at 160% desktop scale.
- winit 0.30.12. In every run the surface reported its own size in `current_extent`, which a
  Wayland surface does not do. The log of a run with the validation layers lists
  `VK_KHR_xlib_surface`.
- Debug build, `vsync = true`.

It was not tried on a native X11 session, on Windows, with another driver, or with a release
build. So it is not known whether it is particular to XWayland, to this driver, or to neither.

## 4. Cause

`frame` (`surge-player/src/lib.rs`) requests a rebuild in three cases:

```rust
None => { self.recreate_swapchain = true; ... }                 // acquire: out of date
self.recreate_swapchain |= swpc_img_data.suboptimal;            // acquire: suboptimal
self.recreate_swapchain |= present_out_of_date || swpc_img_data.suboptimal;   // present
```

The player does not log which of them fired. Runs with temporary log lines at each of the three,
on 2026-12-20, gave this.

**Windowed, `surge-mod-text`:**

| Frame | Acquire | Present |
|---|---|---|
| 0 | ok | ok |
| 1 | ok | ok |
| 2 | ok | `VK_SUBOPTIMAL_KHR` |
| | rebuild, 800x600 | |
| 3 and later | ok | ok |

**`windowed = false`, `surge-mod-text` and `surge-mod-stress`:**

| Frame | Acquire | Present |
|---|---|---|
| 0 | ok | `VK_ERROR_OUT_OF_DATE_KHR` |
| | rebuild, 2560x1600 | |
| 1 | ok | ok |
| 2 | ok | `VK_SUBOPTIMAL_KHR` |
| | rebuild, 2560x1600 | |
| 3 and later | ok | ok |

The out-of-date present of frame 0 is the window going fullscreen. That rebuild is needed and is
not part of this report.

What the runs establish:

1. **It is the third present of the run, in both modes.** It is not the third present of a
   swapchain: in the fullscreen run it is the second present of the rebuilt one.
2. **Nothing visible in the surface changed.** The surface capabilities were logged at each
   swapchain creation. Before and after the extra rebuild, `current_extent`, `min_image_extent`
   and `max_image_extent` are all the size of the window, and `current_transform` is the identity.
3. **It happens once.** After the rebuild, 800 more presents in the windowed run returned no
   suboptimal result.
4. **It also stops when it is ignored.** With the suboptimal result of the present discarded and
   no rebuild made, the next 1100 presents of a windowed run, and the next 500 of a fullscreen
   run, were not suboptimal either. So the driver reports it for one present, and not for as long
   as the swapchain stays as it is.
5. **It does not happen under Wayland.** The same build, windowed, with `WAYLAND_DISPLAY` set,
   made 1100 presents with no suboptimal result.

What is not established: why the driver returns `VK_SUBOPTIMAL_KHR` for that present. One
possibility is the X11 Present extension, through which an X server can tell a client that its
image was copied where it could have been flipped. A driver can report that as a suboptimal
swapchain. This was not checked, and the driver is closed.

The player has rebuilt on a suboptimal present since `835eccf`. A build from before `30a29ad`,
run fullscreen through XWayland, logs the same two rebuilds, so `30a29ad` did not introduce it.

## 5. What is affected

Observed:

- **One extra rebuild, at the third frame of every run through XWayland.** Measured in a debug
  build, with temporary timers:

  | Run | Whole rebuild | Swapchain and databases | Module's `on_swapchain_recreate` |
  |---|---|---|---|
  | `surge-mod-text`, windowed | 11.6 ms | 4.0 ms | 7.7 ms |
  | `surge-mod-stress`, `windowed = false` | 17.7 ms | 10.6 ms | 7.0 ms |

- **The module is told the swapchain was recreated when nothing it depends on changed.** Both
  databases are dropped and built again, and the module uploads its textures and fonts again.

Not observed:

- **Any difference on screen.** The screenshots of the fullscreen run through XWayland and of the
  same run under Wayland have their drawn content on the same pixels.
- **Any difference in frame rate between rebuilding and ignoring.** `surge-mod-stress`,
  fullscreen, logged 83.8 and 81.7 fps with the rebuild, and 79.1 and 83.3 fps with the
  suboptimal result ignored. That module is limited by the CPU in a debug build, so this cannot
  show whether the rebuild makes presentation itself cheaper.

Not checked:

- **Release builds, native X11, Windows, other drivers** (§3).
- **A window that is moved to another monitor or resized by the compositor later in a run.** The
  runs lasted about 7 seconds and nothing was done to the window.

## 6. Workaround

None is needed. The run is correct. Under Wayland, without `env -u WAYLAND_DISPLAY`, the extra
rebuild does not occur, and since `30a29ad` fullscreen works there.

## 7. Fix

Three things were proposed:

- **A. Do nothing, and log the reason** a rebuild was requested.
- **B. Keep the rebuild, and make it cheap when nothing changed:** keep both databases and do not
  call `on_swapchain_recreate` when the new swapchain has the extent and the format of the old one.
- **C. Ignore a suboptimal result** when the surface still has the swapchain's extent and
  transform.

A and B were chosen on 2026-12-21, and both are done. C was not done: it is the only one that
changes what the engine does with a result the Vulkan specification says an application should
act on, and nothing measured can rule out that the driver asked for a reason.

So the swapchain is still rebuilt on the suboptimal present. What changed is what the rebuild
takes with it.

- **The reason is logged (A).** `rebuild.rs` in `surge-player` is new. `PendingRebuild` replaces
  the `recreate_swapchain` flag and keeps every reason a rebuild was requested for: window
  resized, acquire out of date, acquire suboptimal, present out of date, present suboptimal,
  module reload. The player logs them when it rebuilds, as in
  `Recreating swapchain (present suboptimal)`. This line replaces the `Recreating swapchain` line
  that `VulkanContext::recreate_swapchain` logged.
- **The databases are kept when nothing they depend on changed (B).**
  `VulkanContext::recreate_swapchain` now returns whether the new swapchain differs from the old
  one in format or extent. The player builds the databases again and calls
  `on_swapchain_recreate` only when it does, or when a module reload was one of the reasons.
  Otherwise it logs `Swapchain format and extent are unchanged, keeping the databases`.
- **Why keeping them is safe.** A database takes two things from the swapchain: the format, for
  the colour attachment of its pipeline, and the extent, for the letterbox it computes once. It
  holds no swapchain image and no image view. Its buffers for the frames in flight are indexed by
  the context's `current_frame`, which the rebuild sets back to 0 after `device_wait_idle`.
- **A reload always gets a new canvas.** F5 used the same flag. The reloaded module has uploaded
  nothing, and the old module's textures are still in the databases, so a reload must build them
  again whatever the swapchain did. `PendingRebuild::needs_new_canvas` holds that rule, and
  `rebuild_tests.rs` covers it.
- **A resize to the size the swapchain already has requests nothing.** The new log line showed a
  second rebuild at an unchanged size, which this report did not know of. Fullscreen, the
  out-of-date present can come one frame before the `Resized` event. The rebuild it causes
  already makes a 2560x1600 swapchain, because the surface reports its own size, and the event
  then requested another one. The `Resized` handler now stores the size and requests a rebuild
  only when the swapchain has a different extent.
- **The documentation of `on_swapchain_recreate`** (`surge-sdk/src/app.rs`) now says when it is
  called: after the player built the canvas again, which happens when the swapchain changes size
  or format. The comments in both databases, and the one on `Font::load`, say the same.

## 8. Verification

### Runs made on 2026-12-21

On the machine of §3, dev mode, debug build, `surge-mod-2048` (design 500x800). Each run lasted
5 to 9 seconds and was automated. Nobody watched the window.

- **XWayland, windowed, 9 runs.** Every run: one rebuild, for `present suboptimal`, at 500x800,
  with the databases kept. "Creating sprite database" appears once, at start-up.
- **XWayland, `windowed = false`, 11 runs.** Every run rebuilds at 2560x1600 with new databases,
  for `present out of date`. 7 runs then rebuild for `present suboptimal`, with the databases
  kept. The other 4 logged no suboptimal present at all (§9). 3 runs also rebuilt once for
  `window resized` alone, at the same size, with the databases kept (§7).
- **One screenshot of an XWayland fullscreen run**, taken after the rebuild that kept the
  databases. Sprites and text are drawn, and the scene is letterboxed: the board spans x 780 to
  1779, inside the centred 1000x1600 rectangle (x 780 to 1780).
- **Wayland, windowed, 2 runs, and `windowed = false`, 1 run.** One swapchain, 501x800 and
  2560x1600. No rebuild.
- **With `--features validation_layers`:** 3 of the XWayland windowed runs, 1 of the XWayland
  fullscreen runs and the Wayland fullscreen run. None logged a `Vulkan warning` or a
  `Vulkan error`.
- `cargo test --workspace` and `cargo clippy --workspace --all-targets` pass.

After the change to the `Resized` handler, the same day:

- **XWayland, `windowed = false`, 12 more runs.** In 9 the `Resized` event to 2560x1600 came
  after the rebuild for `present out of date`, and no rebuild for `window resized` followed. In
  the other 3 the two reasons came together, as one rebuild. All 12 then rebuilt once for
  `present suboptimal`, with the databases kept.
- **XWayland, windowed, 2 more runs, and Wayland, one run in each mode.** As before the change.
- `cargo test --workspace` and `cargo clippy --workspace --all-targets` pass.

What a rebuild costs, with a temporary timer, through XWayland, before that change:

| Rebuild | Rebuilds timed | Whole rebuild | Of which the swapchain |
|---|---|---|---|
| Fullscreen, extent changed, new databases | 4 | 23.6 to 25.9 ms | 5.7 to 6.8 ms |
| Fullscreen, same extent, databases kept | 5 | 7.0 to 11.1 ms | all of it |
| Windowed, same extent, databases kept | 3 | 2.7 to 3.3 ms | all of it |

The first two rows are from the same 4 runs. A rebuild at the same extent takes 7 to 11 ms where
one with new databases takes about 24. No windowed rebuild with new databases was timed. Before
the fix it was not known how much of a rebuild is the swapchain alone: fullscreen, it is 6 to
7 ms.

### Checks

All passed on 2026-12-21. The F5 check was made by a person at the window. The others rest on the
runs above.

Through XWayland, with the command of §2:

- [x] Windowed: a second swapchain, but no second "Creating sprite database" after start-up.
- [x] `windowed = false`: the rebuild to the size of the screen still happens, and the scene is
      letterboxed as before (one screenshot).
- [x] F5 still reloads the module and rebuilds everything, in both modes. Made by a person at
      the window, windowed and with `windowed = false`. An F5 sent to the window with XTEST from
      a script did not reach the player, so the automated runs could not make this check.
- [x] No validation message, with `--features validation_layers`.

And under Wayland, windowed and with `windowed = false`: one swapchain, as at `30a29ad`.

- [x] Both (runs above).

## 9. Left as it is

The report was closed with these points known. None of them is a reason to keep it open.

- **Why the driver returns `VK_SUBOPTIMAL_KHR`** (§4). The fix does not depend on the answer.
- **Whether it happens on every run.** §1 says once per run. In 4 of the first 11 fullscreen runs
  of §8 no present was suboptimal in 5 to 9 seconds. The 12 later ones and all 11 windowed runs
  had it. A rebuild that does not happen needs no fix, but §1 and point 1 of §4 are not the whole
  picture.
- **Release builds, native X11, Windows, other drivers** (§3), as before.
