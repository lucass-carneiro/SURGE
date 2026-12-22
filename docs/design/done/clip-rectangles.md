# Clip rectangles for sprites and text runs

**Status:** Implemented. Steps 0 to 6 are done, and each has its Resolution. The human checks of
Step 6 passed on 2026-12-20. The swapchain-size bug under Wayland that Step 6 found is outside this
plan. It was fixed on 2026-12-20, and it is reported in
`docs/bugs/done/wayland-swapchain-size.md`.

---

## 1. What is being implemented

A sprite and a text run can each carry an optional **clip rectangle**: an axis-aligned rectangle in
design-resolution pixels. Nothing of that sprite or run is drawn outside it, and nothing outside it
is written to the depth buffer.

- `InstanceInfo` and `TextRun` each gain `clip: Option<ClipRect>`.
- Both instanced-quad pipelines carry the rectangle per instance and discard fragments outside it.
- `surge-sdk` gains the `ClipRect` type with an `intersect` helper, and a clipped variant of
  `draw_text`.

Out of scope, on purpose:

- Clip shapes other than an axis-aligned rectangle: rounded corners, masks, rotated rectangles.
- Soft or anti-aliased clip edges.
- A clip stack inside the engine. Nesting is done by the module with `ClipRect::intersect`.
- The draw order of sprites against text, and the fact that a fully transparent texel still writes
  depth. Both are separate problems of the two pipelines and are not changed here.

## 2. What problem it solves

Any region that shows part of something larger needs clipping: a scrolling list, a text box with
more lines than fit, a viewport into a map, a progress bar that reveals a strip of a sprite. The
engine has no way to express it. The only scissor is the letterbox, set once per draw call for the
whole frame (`sprite_database/mod.rs:758`, `font_database/mod.rs:782`).

A module can work around it for sprites and cannot for text:

- **Sprites.** The module can shrink the quad and its sub-rectangle by hand. `SubTextureInfo` is in
  whole texels, so the result is exact only for a sprite drawn at its native size on whole pixels.
  A stretched sprite shifts by up to a texel at the cut.
- **Text.** A glyph is rasterized and placed by the player. The module sees pen positions and
  nothing about the bitmap, so it can drop a whole glyph or a whole line and cannot cut one. A
  line of text that crosses the edge of a scroll area either pops in and out whole or overflows
  the area.

## 3. Design overview

### 3.0 The settled decisions

| # | Decision | Choice | Rationale |
|---|----------|--------|-----------|
| 1 | How the renderer cuts | **A rectangle per instance, tested in the fragment shader** | Each database keeps its single draw call. The cut is made per window pixel at any scale and any letterbox (§3.4). A discarded fragment writes neither colour nor depth. It keeps working if sprites are ever rotated, which clamping the quad in the vertex shader would not. A Vulkan scissor per group of instances could cut the same pixels, but it would split each database's one draw into many and tie batching to submission order. |
| 2 | How a module states it | **A field on each item** | The canvas is stateless today: every call carries everything it needs. A `set_clip` on the canvas would add hidden state to the trait, and the dev-mode proxy would have to resolve it into per-item rectangles anyway, because sprites and text runs travel in separate lists (`CanvasOps`, `wire.rs:52`). |
| 3 | Shape of `ClipRect` | **The `min` and `max` corners** | They are what the shader consumes and what `intersect` computes. An edge passes through `intersect` unchanged, so an item clipped by `outer` and one clipped by `outer.intersect(&inner)` have the same edge bit for bit wherever `outer` supplies it. `origin` and `extent`, the shape of `SubTextureInfo`, would rebuild the far edge as `origin + extent`, which can differ from the operand's edge by one rounding step and can overflow. |
| 4 | What the fragment test compares | **`gl_FragCoord` against the rectangle in window pixels** | `gl_FragCoord.xy` is the exact pixel centre and is the same for every instance, so all instances with the same rectangle keep the same pixels and the half-open rule of §3.2 holds without exception. Comparing an interpolated design-space position instead would leave each instance with its own interpolation and sub-pixel snapping error, and a ragged edge or a seam wherever a pixel centre lies on a clip edge. The chosen test also needs no interpolated varying and does not read the model or view matrix. |

### 3.1 The data path

```
MODULE
  InstanceInfo { .., clip: Some(ClipRect { min, max }) }         canvas.add_instance
  canvas.draw_text_clipped(&shaped, origin, anchor, color, z, clip)
        └─► TextRun { .., clip: Some(..) }                        canvas.add_text_run

WIRE (dev mode)
  CanvasOps.instances / .text_runs carry the new field; WIRE_VERSION bumped.

PLAYER
  add_instance / add_text_run
      clip_bounds(Option<ClipRect>) -> (min_x, min_y, max_x, max_y), design pixels   pure
      skip the quad if it lies wholly outside the bounds (§3.5)                     pure
      clip_bounds_to_window(bounds, letterbox, design size) -> window pixels        pure
      write the window-pixel vec4 into InstanceRecord.clip

GPU
  vertex:    clip = instance_record.clip     -> varying, flat
  fragment:  sample the texture, then: if gl_FragCoord.xy is not inside clip: discard
```

### 3.2 `ClipRect` (`surge-sdk`)

```rust
pub struct ClipRect {
    pub min: Vector2<f32>,   // top-left corner, design pixels, y-down; inside the rectangle
    pub max: Vector2<f32>,   // bottom-right corner, design pixels; outside the rectangle
}

impl ClipRect {
    pub fn intersect(&self, other: &ClipRect) -> ClipRect;
}
```

- The space is the one sprites are placed in and the cursor is reported in.
- The fields are the two corners, and not `origin` and `extent` as in `SubTextureInfo` (§3.0,
  row 3). The area of a panel at `position` with `size` is
  `ClipRect { min: position, max: position + size }`. The values are `f32`, because a clip edge
  does not have to sit on a whole pixel.
- The rectangle is half-open: a point is inside when `min <= p < max`. Two regions that state a
  shared edge with the same value never both draw a pixel on it and never leave a gap (§3.4).
- An empty rectangle (`max <= min` on either axis) clips everything. `intersect` of two rectangles
  that do not overlap is empty by this rule with no special case, and so is the result when either
  operand is empty.
- `intersect` takes the larger `min` and the smaller `max` on each axis, so every edge of the
  result is an edge of one operand, unchanged.
- `intersect` returns an empty rectangle when any component of either operand is not finite. It
  cannot be written with `f32::max` and `f32::min` alone: both return the other operand when one
  is NaN, which would turn a bad rectangle into a valid one and contradict §3.3.
- A scroll area inside another scroll area is `outer.intersect(&inner)`, computed by the module.

### 3.3 The instance record and the "no clip" encoding

Both records gain one `vec4 clip` holding `(min_x, min_y, max_x, max_y)` in window pixels:

| Record | Today | With `clip` |
|--------|-------|-------------|
| Sprite `InstanceRecord` | mat4, vec4, vec4, uint: 100 bytes, padded to **112** | mat4, vec4, vec4, **vec4**, uint: 116 bytes, padded to **128** |
| Font `InstanceRecord` | mat4, vec4, vec4: **96** | mat4, vec4, vec4, **vec4**: **112** |

Both layouts are `std430` on the GLSL side and `#[repr(C, align(16))]` on the Rust side. In the
sprite record the new field goes before `material`, so the `uint` stays last. The order is required
for correctness. `std430` aligns a `vec4` to 16 bytes, while a `nalgebra::Vector4<f32>` inside a
`#[repr(C)]` struct is aligned to 4. A `vec4` placed after the `uint` would sit at offset 112 in the
shader and at offset 100 in the Rust struct. With the `uint` last, the only padding is at the tail,
where `align(16)` on the Rust side and the array stride on the GLSL side agree.

The four floats are made by two pure functions.

`clip_bounds` turns `Option<ClipRect>` into bounds in design pixels. The cull test of §3.5 works on
these:

- `None` becomes the largest finite rectangle (`f32::MIN` to `f32::MAX` on both axes). Infinities
  and NaN are kept out of the record because a Vulkan implementation may assume that shader
  operands are neither, unless the shader asks for `SignedZeroInfNanPreserve`.
- `Some` becomes `(min, max)`, the fields as they are.
- A rectangle that is empty, or that has a field that is not finite, becomes the one canonical
  empty value `(0, 0, 0, 0)`. A bad value then hides the item instead of silently disabling the
  clip.

`clip_bounds_to_window` maps those bounds to window pixels. The record holds the result and the
shader tests against it (§3.4). The function takes the letterbox rectangle and the design size, and
is the inverse of the existing `window_to_design`:

```
window_x = design_x * letterbox_width  / design_width  + letterbox_x
window_y = design_y * letterbox_height / design_height + letterbox_y
```

- The product is formed before the division, and no scale factor is precomputed. For a design
  coordinate on a whole or half pixel the product is exact, so the quotient is the correctly
  rounded value of the true one. An edge that truly falls on a pixel centre is then computed as
  exactly that centre, and the half-open rule decides the pixel instead of a rounding error.
- The result is clamped to `f32::MIN ..= f32::MAX`. A large finite bound times a letterbox scale
  above one overflows to infinity. Clamping keeps the record finite and keeps a rectangle that is
  valid in design pixels valid. Treating the overflow as an empty rectangle would hide an item
  whose rectangle is only very large, for example one that bounds a single axis and puts
  `f32::MAX` on the other, and it would hide it in fullscreen and not in a window.
- An instance with no clip does not go through the mapping. Its record gets the largest finite
  rectangle as it is. Every sprite and run that exists today is such an instance, and four
  divisions for each would buy nothing.
- The canonical empty value maps to a rectangle with `min == max`, which is still empty. It does
  not reach a record in practice, because the cull test rejects it first.

Each database computes the letterbox rectangle once, in `new`, and stores it. `draw` recomputes it
every frame today (`sprite_database/mod.rs:747`, `font_database/mod.rs:771`). It changes to set the
viewport and the scissor from the stored value, so the clip mapping and the viewport come from one
value and cannot disagree. Storing it is valid because the player rebuilds both databases whenever
it rebuilds the swapchain (`surge-player/src/lib.rs:160`), so the extent cannot change during the
life of a database.

The two functions together guarantee that the shader never sees a non-finite bound, and the
canonical empty value is what the cull test of §3.5 recognises.

Every instance carries a rectangle, clipped or not, so the shaders have no branch on "is there a
clip".

### 3.4 The shaders

Vertex shader, both pipelines. It only passes the rectangle on:

```glsl
layout(location = N) flat out vec4 clip;

clip = instance_record.clip;
```

Fragment shader, both pipelines, **after** the texture is sampled:

```glsl
layout(location = N) flat in vec4 clip;

vec4 texel = texture(...);   // unchanged, in uniform control flow

bool inside = all(greaterThanEqual(gl_FragCoord.xy, clip.xy))
           && all(lessThan(gl_FragCoord.xy, clip.zw));
if (!inside) {
    discard;
}
```

The sample comes first because GLSL leaves implicit derivatives undefined after a `discard` that
only some fragments of a primitive take, and `texture()` needs them to pick its level of detail
and, in the sprite pipeline, for anisotropic filtering. Sampling before the test costs one fetch
for a fragment that is then thrown away, and only on quads that straddle a clip edge, because §3.5
removes the ones wholly outside.

The shaders are compiled for Vulkan 1.3 (SPIR-V 1.6), and for that target glslang emits `discard`
as `OpDemoteToHelperInvocation`. The device must therefore enable `shaderDemoteToHelperInvocation`,
a feature every Vulkan 1.3 device supports. Without it the validation layers reject both fragment
shaders (Step 6, findings). A demoted invocation carries on as a helper, so derivatives stay
defined for its neighbours. Sampling first is still kept, because it does not depend on how the
compiler lowers `discard`.

The test is written as "keep if inside" and negated, so that a NaN, if it compares as IEEE says,
discards the fragment instead of drawing it unclipped. This is a second line of defence and not a
guarantee: the implementation may assume there are no NaNs (§3.3). The guarantee is that neither
operand can be one. `gl_FragCoord` is always finite, and §3.3 keeps the bounds finite.

`gl_FragCoord.xy` is the centre of the pixel in framebuffer coordinates: `(i + 0.5, j + 0.5)` with
the origin at the top-left corner of the swapchain image, letterbox bars included. That is why the
bounds carry the letterbox offset. The value is exact and does not depend on the instance, on the
model matrix or on the view matrix. Two consequences:

- **Instances agree.** Every instance with the same rectangle makes the same decision for a pixel,
  and two rectangles that share an edge value split the pixels along it with no gap and no
  overlap. A row of glyphs is cut along one straight line. The result is the one a scissor
  rectangle per instance would give, with each edge rounded to the nearest pixel boundary.
- **The rectangle is in screen space.** It is fixed to the letterboxed image. Today that is the
  same as world space, because both databases build the view matrix with the eye at x = y = 0
  (`make_view`, `render_common.rs:40`, called with a zero vector). A camera that moves the eye
  would leave clip rectangles where they are on screen, which is what a scroll area wants. The
  CPU cull of §3.5 would then have to move the quad into screen space before comparing.

One relation stays inexact: a clip edge against the edge of a quad drawn at the same design
coordinate. The quad's edge goes through the shader's matrices and the rasterizer's sub-pixel
snapping (`subPixelPrecisionBits`, of which the specification requires only 4). The clip edge goes
through the mapping of §3.3. Where the true edge lies exactly on a pixel centre, the two can land on
different sides of it. A quad that exactly fills its clip rectangle can then lose one row or column
of pixels at that edge. It can never gain one, because the clip only removes pixels. At the design
resolution an edge on a whole design pixel is half a pixel away from every centre and is safe. An
edge on a half pixel, or an edge under a fractional letterbox scale, can hit the case.

### 3.5 Culling on the CPU

An instance whose quad lies wholly outside its clip rectangle would be discarded fragment by
fragment. The player skips it instead, before writing the record:

- A sprite's quad is `position` to `position + scale`. A negative scale is legal, so the bounds are
  the min and max of the two corners.
- A glyph's quad is known after the glyph cache lookup (`glyph_quad`, `glyph_cache.rs:137`).

The test works in design pixels, on the bounds `clip_bounds` returns, before they are mapped to
window pixels. It rejects a quad when the bounds are the canonical empty value, or when on either
axis `quad_max <= clip_min` or `quad_min >= clip_max`. This matches the half-open rule of §3.2: a
quad that only touches the rectangle from outside covers no pixel centre inside it. The test must
never reject a quad of which a pixel lies inside the rectangle, and it never does. It rejects only
when the two half-open rectangles share no point in design pixels, and the mapping of §3.3 never
reverses the order of two coordinates, so they share no pixel centre in window pixels either.

This is a pure function of two rectangles, tested without a GPU. It matters for the per-frame
instance budgets more than for fill rate: a module that submits a long list or a long text and lets
the clip rectangle select the visible part spends budget only on what can be seen.

Where the test sits in each function matters:

- **Sprites.** In `add_instance` it runs after the `texture_id` check and **before** the budget
  check. A culled sprite then never takes a slot and is never counted as dropped. Run after the
  budget check, a module at a full budget would be warned about sprites that could not have been
  seen.
- **Glyphs.** In `add_text_run` it runs immediately before `emit_glyph_instance`, **after** the
  new glyph's bitmap has been staged for upload. `get_or_insert` reserves the atlas cell and
  caches the entry on the first lookup. If a culled glyph skipped the staging, its cell would
  never be written, and the same glyph would be a cache hit that samples an unwritten cell as soon
  as it scrolls into view. Scrolling text into a clip rectangle is the main use of this plan, so
  this order is not optional.
- The glyph budget check stays where it is, at the top of the loop. Once the glyph buffer is full
  the rest of the run is counted as dropped without being looked up, so the count can include
  glyphs the clip would have culled. It is already an upper bound today, since it includes glyphs
  that draw nothing. This is the false warning that the sprite order above avoids, and for glyphs
  it is accepted: a run that lies wholly outside its rectangle still raises the warning when it
  arrives at a full buffer. Avoiding it would mean looking up, and on a miss rasterizing, every
  glyph of every run past a full buffer, only to learn that it is culled.

It does not reduce the work of the module, of the dev-mode wire, or of glyph rasterization. A glyph
is rasterized into the atlas before its quad is known, so a culled glyph still costs a cache entry
and an atlas cell the first time it appears. The atlas is one fixed page with no eviction, so a
long clipped text fills it with glyphs that may never be shown.

### 3.6 The module-facing API

```rust
// Sprites: one more field.
canvas.add_instance(&InstanceInfo {
    position, scale, z, texture_id, color_multiplier,
    subtexture_info: None,
    clip: Some(panel),
});

// Text: a second method next to draw_text, which keeps its signature.
canvas.draw_text_clipped(&shaped, origin, anchor, color, z, panel);
```

`InstanceInfo` is built by struct literal and has no `Default`, so every existing literal gains
`clip: None`: three in `surge-mod-2048`, two in `surge-mod-default`, one in `surge-mod-stress`,
and the test fixtures in `surge-sdk` (`sprite.rs`, `proxy.rs`, `wire.rs`, `dev.rs`). A module
outside this repository fails to compile until it adds the field, which is the intended signal.

`draw_text` keeps its five arguments and forwards to the same code with `None`. It has seven call
sites (five in `surge-mod-text`, one in `surge-mod-2048`, one in `surge-sdk/tests/shaping.rs`), and
none of them wants a clip. Whether to change its signature instead is §6.1.

The clip applies to a whole text run. A run is one line in one style, so this is the natural grain,
and it keeps `TextRun` at one rectangle regardless of glyph count.

### 3.7 What it costs

- **GPU memory.** 16 bytes more per record in both databases: 112 to 128 for sprites, 96 to 112
  for glyphs. Each database allocates its whole budget once per frame in flight (two), so the
  allocation grows by 32 bytes per unit of budget: 128 KiB per database at the default 4096, and
  1.6 MB for the sprite database at the 50,000 that `surge-mod-stress` configures.
- **Upload.** Only the records queued in a frame are written, so the bytes written per queued
  instance grow by 14 percent for sprites and 17 percent for glyphs.
- **Dev-mode wire.** One byte per sprite and per run when there is no clip; 17 bytes when there is.
- **CPU.** One rectangle comparison per sprite and per glyph for the cull. Four multiplications
  and four divisions per clipped sprite and per clipped run for the mapping, and none for an item
  with no clip.
- **Fragment shader.** One more flat varying, one rectangle test and a possible `discard` per
  fragment. A shader that can discard cannot write depth before it has run, which limits what the
  early depth test can save. The modules in this repository draw few overlapping layers, so this is
  expected to be unmeasurable. Step 6 measures the varying and the test for the sprite pipeline. It
  does not measure the early depth cost: `surge-mod-stress` tiles the screen with one layer of
  sprites that do not overlap, so it has no hidden fragment for the early depth test to save. That
  cost, and every cost of the font pipeline, which has no stress module, stay expectations (§5).

## 4. Implementation plan

Each step compiles and is testable on its own. No automated test needs a GPU or a window: the
logic that faces the GPU is kept in pure helpers. Steps 4, 5 and 6 also have a manual check at a
window, because nothing else exercises the shaders (§5). Tests go in files separate from the module
code.

### Step 0: **[DONE]** `ClipRect` (`surge-sdk`, no GPU)

Add `ClipRect` with `intersect` in a new module next to `sprite.rs`, re-exported from `lib.rs`.
Derive `Debug`, `Clone`, `Copy`, `PartialEq`, `Serialize`, `Deserialize`. Its rustdoc states the
coordinate space, the half-open rule and what an empty rectangle does (§3.2). Nothing uses it yet.

**Verification:** unit tests for `intersect`: overlapping, nested, touching at an edge (empty),
disjoint (empty), an operand that is already empty, an operand with `max < min` (empty), and a NaN
or an infinity in any field of either operand (empty). For the overlapping and nested cases, every
edge of the result is equal, with `==`, to the edge of the operand it came from. A postcard
round-trip test.

### Step 1: **[DONE]** The field on `InstanceInfo` and `TextRun`; wire bump (`surge-sdk`, modules)

Add `clip: Option<ClipRect>` to both structs. Bump `WIRE_VERSION` by one from its value at the time
the step lands. Add `clip: None` to every literal listed in §3.6 and to the `TextRun` literals
(`shaping.rs`, the fixtures in `proxy.rs`, `wire.rs`, `remote_app.rs` and
`tests/text_run_round_trip.rs`). The player ignores the field, so nothing is clipped yet.

Before changing anything, record the baseline for Step 6: the frame time `surge-mod-stress` logs on
the commit before this step, in the staged binary and in dev mode, on the machine that will make
the later measurement. The baseline is taken here and not before Step 4 because this step already
adds a byte per sprite to the dev-mode wire.

**Verification:** the existing `InstanceInfo` and `TextRun` round-trip tests and the `CanvasOps`
round-trip test in `wire.rs` are extended so at least one sprite and one run carry `Some(..)`.
`InstanceInfo` has no `PartialEq`, so its test gains an explicit assertion on `clip`. The headless
reload tests in `surge-player` still pass at the new wire version. `cargo test --workspace` green,
apart from those reload tests where they already fail for the Cargo-layout reason recorded in
`docs/design/done/render-budgets.md`, Step 0. In that case the wire bump is checked by running one
module in dev mode.

**Resolution:** `InstanceInfo` and `TextRun` gained `clip: Option<ClipRect>` as their last field,
with a rustdoc line that points to `ClipRect`. `WIRE_VERSION` went from 4 to 5. `clip: None` was
added to every literal named in the step: the six module literals, the `draw_text` literal in
`shaping.rs` and the fixtures in `dev.rs`, `proxy.rs`, `wire.rs` and `remote_app.rs`. The
`InstanceInfo` round-trip test in `sprite.rs` and `tests/text_run_round_trip.rs` now carry
`Some(..)`. The first gained an explicit `assert_eq!` on `clip`, and the second compares the whole
run with `PartialEq`. The `CanvasOps` round-trip in `wire.rs` sets a clip on the second sprite and
the second run and leaves the first of each at `None`, so both encodings are covered. There were
no deviations from the plan.

`cargo test --workspace --no-fail-fast` passes in full, including both `remote_app.rs` tests.
`reload_recovers_from_a_crashed_module` builds `surge-mod-default` and handshakes at wire version
5, so the Cargo-layout failure that Step 0 of `render-budgets.md` records did not occur here and
the dev-mode fallback check was not needed. `cargo clippy --workspace --all-targets` reports no
warnings.

Baseline for Step 6, taken on `88c403a` (the commit before this step) in a separate worktree:
`surge-mod-stress`, 50,000 sprites, 800 x 600 windowed, vsync and FPS cap off, release builds.
Each run lasted 45 s, which is 21 windows of 2 s after the discarded startup window. Hardware:
Intel Core i9-14900HX, NVIDIA GeForce RTX 4090 Laptop GPU, driver 620.85.02.

| Build | fps | Mean | Worst (range over windows) |
|-------|-----|------|----------------------------|
| Staged release binary | 877–903 | 1.11–1.14 ms | 1.20–15.78 ms |
| Dev mode, release player and module, after warm-up | 147–153 | 6.55–6.84 ms | 7.29–10.87 ms |

Dev mode warms up over its first five windows (3.58, 4.49, 4.48, 5.98, 6.59 ms), and two separate
runs showed the same curve. Its row covers only the 16 windows after that. The staged binary has no
warm-up. Step 6 should use the same run length and also leave out the first ten seconds in dev
mode. Otherwise the early windows make dev mode look up to twice as fast as it settles.

### Step 2: **[DONE]** `draw_text_clipped` (`surge-sdk`, no GPU)

Add `draw_text_clipped` to `TextCanvasExt`. `draw_text` and the new method share one private free
function in `shaping.rs` that takes `Option<ClipRect>` and builds the `TextRun`. It is a free
function because a trait cannot have a private method.

**Verification:** a test in `surge-sdk/tests/shaping.rs` that `draw_text` emits a run with
`clip: None` and `draw_text_clipped` emits the same glyphs with the given rectangle.

**Resolution:** `TextCanvasExt` gained `draw_text_clipped`, which takes the five arguments of
`draw_text` and then `clip: ClipRect`. Both methods call the private free function
`build_text_run` in `shaping.rs`. It holds the anchor and glyph placement that used to be inline
in `draw_text` and takes `Option<ClipRect>`. The method's rustdoc points to `ClipRect`. `draw_text`
keeps its signature, so no call site changed. The new test
`draw_text_clipped_emits_the_same_run_with_the_given_clip` draws the same shaped text once with
each method. It checks `clip` on both runs, and it checks that the runs are equal with `PartialEq`
once the clipped run's `clip` is set to `None`. There were no deviations from the plan.
`cargo test --workspace --no-fail-fast` passes and `cargo clippy --workspace --all-targets` reports
no warnings.

### Step 3: **[DONE]** Pure clip helpers (`surge-core`, no GPU)

Add to `render_common.rs`: `clip_bounds(Option<ClipRect>) -> Vector4<f32>` and
`clip_bounds_to_window`, which takes the bounds, the letterbox rectangle and the design size
(§3.3), and the cull test of §3.5, taking a quad's position and scale and the four design-pixel
bounds. Nothing calls them yet. `render_common` is a private module, so all three carry
`#[allow(dead_code)]` until Step 4 removes it.

**Verification:** in `render_common_tests.rs`.

- `clip_bounds`: `None` gives the largest finite rectangle; a normal rectangle gives `(min, max)`;
  a NaN or an infinity in any field gives the canonical empty value; so does `max <= min` on either
  axis.
- `clip_bounds_to_window`: the identity when the letterbox is the design size at the origin. For
  the 500x800 design on a 1920x1080 target that the `letterbox` tests already use (675x1080 at
  x = 622), `(0, 0)` maps to `(622, 0)` and `(500, 800)` to `(1297, 1080)`, and a mapped point
  goes back through `window_to_design` to where it started. On the same target the design
  coordinate `x = 10` maps to exactly `635.5`, a pixel centre. A bound of `f32::MAX` or
  `f32::MIN` stays finite under a scale above one. The canonical empty value stays empty.
- The cull test: a quad inside, straddling an edge, touching an edge from outside (rejected),
  fully outside on each of the four sides, a quad with negative scale on each side of an edge, the
  bounds of `None` (never rejected), and the canonical empty value (always rejected, including for
  a quad that contains the point `(0, 0)`).

**Resolution:** `render_common.rs` gained three `pub(crate)` functions, each with
`#[allow(dead_code)]`. `clip_bounds(Option<ClipRect>) -> Vector4<f32>` returns the bounds of §3.3.
`clip_bounds_to_window(bounds, letterbox, design_w, design_h)` takes the letterbox as the
`(x, y, width, height)` tuple that `letterbox` already returns, so Step 4 can store that value as
it is. It forms each product before the division and clamps the result to `f32::MIN ..= f32::MAX`.
The cull test is `quad_outside_clip(position, scale, bounds) -> bool`, which takes the
`(position, scale)` pair that both a sprite and `glyph_quad` provide.

There was one deviation. The cull test rejects any empty bounds (`max <= min` on either axis, or a
NaN), not only the exact value `(0, 0, 0, 0)`. For every value `clip_bounds` can return, the two
rules give the same answer. The general one does not depend on comparing floats for equality.

One edge case is documented in the rustdoc and not in §3.5. With the bounds of `None`, a quad is
rejected if it lies wholly at or beyond `f32::MIN` or `f32::MAX` (for example a position of
`f32::MAX` with a positive scale). Such a quad can never be on screen, so "never rejected" holds for
every quad that could be drawn.

The 17 new tests in `render_common_tests.rs` cover every case the step lists. The round-trip test
calls `sprite_database::window_to_design` and first asserts that `letterbox` gives the
`(622, 0, 675, 1080)` the other tests use, so the two functions are tied to the same rectangle. It
checks a point on a whole pixel, one on a quarter pixel and the two corners.

The identity case is exact only where the product is exact. For whole and half design pixels the
result equals the input with `==`, and those include every pixel centre. For other coordinates,
such as `799.999`, `x * 800 / 800` rounds the product and the result can be one ulp off. The test
checks those to within one ulp. The error can change a pixel only for an edge that already lies
within one ulp of a pixel centre without being on it, which no coordinate a module would choose
does in practice. It does mean that the
"identity" of Step 3's verification and of §5 holds bit for bit only on whole and half pixels. `cargo test --workspace --no-fail-fast`
passes, `cargo clippy --workspace --all-targets` reports no warnings, and the two changed files are
formatted with rustfmt.

### Step 4: **[DONE]** Sprite pipeline (`surge-core`)

Add `clip` to the sprite `InstanceRecord` and to `sprite.vert`, pass it flat to `sprite.frag`, and
add the discard after the texture sample (§3.4). `SpriteDatabase::new` computes the letterbox
rectangle once and stores it, and `draw` sets the viewport and the scissor from the stored value
(§3.3). `add_instance` gets the design-pixel bounds from `clip_bounds`, skips an instance the cull
test rejects, before the budget check (§3.5), and fills the field with the bounds mapped by
`clip_bounds_to_window`, or with the unmapped bounds when there is no clip.

**Verification:** `gpu_struct_layout_matches_glsl` is updated to 128 bytes and gains
`offset_of!` assertions for every field, so a field in the wrong position on the Rust side fails
the test and not only a wrong total size. The build compiles the GLSL (`build.rs` fails hard
otherwise). Manual, with `--features validation_layers`: the checked-in modules render as before,
with no validation message, in a window and with `windowed = false`. The fullscreen run is what
shows that `draw` still letterboxes correctly from the stored rectangle.

**Resolution:** The sprite `InstanceRecord` gained `_clip: Vector4<f32>` between
`_subtexture_data` and `_material_id`, in Rust and in `sprite.vert`. The vertex shader passes it
to `sprite.frag` as a flat varying at location 3. The fragment shader samples the texture into a
local first, then runs the half-open `gl_FragCoord` test of §3.4 and discards outside it.
`SpriteDatabase` gained a `letterbox` field. `new` sets it from `letterbox` and the swapchain
extent, and `draw` sets the viewport and the scissor from it and no longer reads the extent.
`add_instance` calls `clip_bounds` and `quad_outside_clip` after the `texture_id` check and before
the budget check. It fills `_clip` with `clip_bounds_to_window` of the bounds when the sprite has
a clip, and with the unmapped bounds when it has none. The three helpers in `render_common.rs`
lost their `#[allow(dead_code)]`, since each now has a caller. There were no deviations from the
plan.

`gpu_struct_layout_matches_glsl` now asserts the offsets 0, 64, 80, 96 and 112 for the five
fields, a size of 128 and an alignment of 16. The build recompiled both shaders without error.
`cargo test --workspace --no-fail-fast` passes, `cargo clippy --workspace --all-targets` reports
no warnings, and `cargo fmt --check` is clean.

The manual check at a window, with `--features validation_layers`, windowed and with
`windowed = false`, has not been run yet. No checked-in module sets a clip, so it checks that
nothing changed for sprites with no clip and that `draw` letterboxes from the stored rectangle.

*Later finding.* The first manual pass, in Step 6, found that this step's `discard` makes the
validation layers reject `sprite.frag`, because the device did not enable
`shaderDemoteToHelperInvocation`. The device now enables it (Step 6, findings).

*Later result.* Run C of Step 6 was this manual check. It passed on 2026-12-20 for
`surge-mod-default`, `surge-mod-2048` and `surge-mod-stress`, windowed and fullscreen (Step 6,
result of the human checks).

### Step 5: **[DONE]** Font pipeline (`surge-core`)

The same change for the font `InstanceRecord`, `font.vert`, `font.frag`, `FontDatabase::new` and
`draw`. `add_text_run` computes the design-pixel bounds and the window-pixel bounds once per run
and applies the cull test per glyph. The test goes immediately before
`emit_glyph_instance`, after a new glyph's upload has been staged, for the reason given in §3.5.
It must not be placed next to the `draws_nothing()` check that follows the cache lookup.
`glyph_quad` is called inside `emit_glyph_instance` today. The call moves up into the loop of
`add_text_run`, so the cull test has the quad, and `emit_glyph_instance` takes the quad and the
window-pixel bounds as arguments.

**Verification:** the font `gpu_struct_layout_matches_glsl` is updated to 112 bytes with
`offset_of!` assertions. Manual, with validation layers: `surge-mod-text` and `surge-mod-2048`
render as before, in a window and with `windowed = false`. The order of staging and culling has no
automated test, because `add_text_run` needs a device; Step 6 checks it at the window.

**Resolution:** The font `InstanceRecord` gained `_clip: Vector4<f32>` as its last field, after
`_subtexture_data`, in Rust and in `font.vert`. The record has no `uint`, so no field order is
forced and there is no padding. The vertex shader passes it to `font.frag` as a flat varying at
location 2. The fragment shader samples the atlas into a local first, then runs the same half-open
`gl_FragCoord` test as `sprite.frag` and discards outside it. `FontDatabase` gained a `letterbox`
field, set in `new` from `letterbox` and the swapchain extent, and `draw` sets the viewport and the
scissor from it and no longer reads the extent.

`add_text_run` computes `clip_bounds` and, when the run has a clip, `clip_bounds_to_window` once,
before the glyph loop. The `glyph_quad` call moved from `emit_glyph_instance` into the loop. It
runs after the bitmap of a new glyph has been staged, and `quad_outside_clip` follows it directly
and `continue`s past a culled glyph. The `draws_nothing()` check and the glyph budget check stay
where they were. `emit_glyph_instance` now takes the quad's position and scale and the window-pixel
bounds instead of the pen position. A comment at the cull test states why it must come after the
staging. There were no deviations from the plan.

`gpu_struct_layout_matches_glsl` in `font_database/tests.rs` now asserts the offsets 0, 64, 80 and
96 for the four fields, a size of 112 and an alignment of 16. The build recompiled both font
shaders without error. `cargo test --workspace --no-fail-fast` passes and
`cargo clippy --workspace --all-targets` reports no warnings. The changed Rust files are formatted.
`cargo fmt --check` reports one diff, in `surge-mod-stress/src/lib.rs`, which this step did not
touch and which dates from Step 1.

The manual check at a window, with `--features validation_layers`, windowed and with
`windowed = false`, has not been run yet. No checked-in module sets a clip on a text run, so it
checks that text with no clip renders as before and that `draw` letterboxes from the stored
rectangle.

*Later finding.* The same validation error as in Step 4, for `font.frag`, and the same fix (Step
6, findings).

*Later result.* Runs A, B and C of Step 6 were this manual check, for `surge-mod-text` and
`surge-mod-2048`. They passed, windowed and fullscreen, the last of them on 2026-12-20 (Step 6,
result of the human checks).

### Step 6: **[DONE]** Demonstration, measurement, docs

Show both paths on screen in a checked-in module (which one is §6.2): a column of text lines that
scrolls behind a fixed clip rectangle, so glyphs are visibly cut mid-height at the top and bottom
edges, and a sprite larger than its clip rectangle. The text must hold lines that start outside
the rectangle and scroll into it, with glyphs that nothing has drawn before at that size, in that
frame or in an earlier one, so that a glyph is first looked up while it is culled (§3.5). The glyph
cache lives until the swapchain is rebuilt, so a glyph that was visible once no longer tests this.

The demonstration also draws a frame of sprites around the text rectangle, at the same design
coordinates as the rectangle, so that a clip that is offset or scaled wrongly shows as a cut that
does not line up with the frame.

Run it twice. Once windowed, where the window is the design resolution, with the clip edges on
half-pixel design coordinates, so pixel centres lie exactly on the edges and the half-open rule
decides them. Once with `windowed = false` on a monitor whose resolution is not a multiple of the
design resolution and whose aspect ratio differs from the design's, so the cut is seen under a
fractional letterbox scale and a letterbox offset. The window cannot be resized, so borderless
fullscreen is the only way to get a scale other than one. The windowed run cannot show a mistake in
the mapping of §3.3, because there the mapping is the identity.

Record in this step's Resolution:

- That nothing bleeds outside the rectangle, and that glyphs scrolling into it are drawn correctly
  the first time they become visible.
- That the cut edge is one straight line across neighbouring glyphs and stays put while the text
  scrolls, in both runs. The test is exact (§3.4), so a ragged or moving edge is a bug and not a
  known limit.
- That in the fullscreen run the cut lines up with the frame of sprites to within one pixel (§3.4
  explains the one pixel).
- The frame time `surge-mod-stress` logs after Steps 4 and 5, next to the baseline taken in Step 1,
  in the staged binary and in dev mode, with the sprite count and the hardware. It measures the
  sprite path with no clip set, which is the cost every existing module pays: the larger record,
  the cull comparison, the varying and the test, and in dev mode the extra byte per sprite on the
  wire. It does not
  measure the early depth cost (§3.7).

The rustdoc of `InstanceInfo::clip`, `TextRun::clip` and `draw_text_clipped` points to `ClipRect`.
The README has no section on the drawing API, so nothing is added there.

**Verification:** the observations above, by a human at the window. `cargo test --workspace` green.

**Resolution:** The demonstration is in
`surge-mod-text`, the alternative of §6.2, which the author chose because the frame needs sprites
in the same module as the text. The module gained two assets. `white.png` is an 8x8 solid white
texture, tinted by `color_multiplier` for the frames. `awesomeface.png` is copied from
`surge-mod-default`. The existing sample lines are kept, moved up to make room.

- **Text.** Sixteen lines at 26 px, a size no other text in the module uses, scroll up at 20 design
  pixels per second through the clip rectangle `(40.5, 230.5)` to `(400.5, 530.5)`, and wrap. All
  sixteen are submitted every frame. The first ten use only lowercase letters and spaces, and
  start inside the rectangle or just above it. The last six use no lowercase letter and start
  wholly below it, so each of their glyphs is first looked up while it is culled. Three lines are
  wider than the rectangle and are also cut at its right edge.
- **Sprite.** The face, 420 pixels square, moves on a circle of radius 90 around the centre of the
  clip rectangle `(460.5, 230.5)` to `(760.5, 530.5)`, which is 300 pixels square. It is cut on at
  least one side on each axis at every moment.
- **Frames.** Four bars, 4 pixels thick, surround each rectangle with their inner edges at its
  coordinates. The bars have no clip. Text is drawn in front of them (z 0.5 against 0.25), so text
  that crossed its clip would show on top of the frame.
- Every clip edge is on a half-pixel coordinate. Space pauses and resumes the scroll and the drift,
  so the edge can be inspected on a still frame.

There was one addition to the step: `src/lib_tests.rs` checks the properties the demonstration
relies on. The tests check that the clip edges are on half pixels and that the two groups of lines
use disjoint glyphs. They check that the hidden lines start wholly below the rectangle, that the
column wraps, that the inner edges of each frame equal the clip edges with `==`, and that the face
is larger than its clip. The README now describes the module's clip demonstration and lists
`surge-mod-text` among the crates with tests.

A dev-mode run, windowed, showed both paths working on a screenshot. The six hidden lines scrolled
in and drew correctly, and the text and the face were cut at the frames. The screenshot was scaled
by the desktop, so it cannot confirm the edges to the pixel.

#### Findings of the first human pass (2026-12-14)

The first pass was run in dev mode with `--features validation_layers`, on Linux under a Wayland
session.

**Run A, windowed, 800x600.** The five visual checks passed. Nothing showed on or outside either
frame. The six hidden lines were correct the first time they scrolled in. The cuts were straight
and steady, and sat against the inner edge of the frames on all sides. The face was cut by all
four edges in turn. The validation check failed with this message, once per fragment shader:

```
Vulkan error (Validation): vkCreateShaderModule(): SPIR-V Capability DemoteToHelperInvocation was
declared, but one of the following requirements must be met
(VkPhysicalDeviceVulkan13Features::shaderDemoteToHelperInvocation OR
VkPhysicalDeviceShaderDemoteToHelperInvocationFeaturesEXT::shaderDemoteToHelperInvocation).
(VUID-VkShaderModuleCreateInfo-pCode-08740)
```

- *Cause.* `build.rs` compiles the shaders with `--target-env vulkan1.3`, which gives SPIR-V 1.6.
  For that target glslang emits the GLSL `discard` as `OpDemoteToHelperInvocation`, which needs
  the `DemoteToHelperInvocation` capability. Compiled for `vulkan1.2` (SPIR-V 1.5), the same
  shader gives `OpKill` and needs nothing. The device enabled only `dynamicRendering` and
  `synchronization2` from the Vulkan 1.3 features.
- *Where it started.* `256ea43` (Step 4), which put the first `discard` in `sprite.frag`. Step 5
  added the second, in `font.frag`. Neither shader has a `discard` at `e0b5f20`. No automated
  test creates a shader module, and the stress measurement used release builds without the
  layers, so nothing caught it before the window.
- *Fix.* `create_logical_device` now enables `shaderDemoteToHelperInvocation`, and
  `device_has_required_features` requires it next to the other 1.3 features. Vulkan 1.3 requires
  every device to support the feature, so the check rejects no device that was accepted before.
  Demote is also the semantics §3.4 wants: a demoted invocation becomes a helper, so its
  neighbours keep defined derivatives. The other way out, compiling for `vulkan1.2` so `discard`
  becomes `OpKill`, would change how every shader is compiled to avoid enabling one feature.
- *After the fix.* A windowed run of `surge-mod-text` of about 8 seconds, with the validation
  layer loaded, logged no `Vulkan warning` and no `Vulkan error`. That run was automated and
  nobody watched the window, so check A.6 below is still to be done by a person.

**Run B, `windowed = false`, monitor 1920x1080 (16:9).** The image was not letterboxed. The scene
sat at 1:1 in the top-left corner of the screen. With that, the observations of run A held, but
only at scale 1, so they repeat run A and do not test the mapping. The check that the cut lines up
with the frame under a fractional scale could not be done. The validation message was the same as
in run A.

- *This is not a regression from Steps 4 and 5.* Those steps moved the call to `letterbox` from
  `draw` into `new`. The player builds both databases again every time it rebuilds the swapchain
  (`surge-player/src/lib.rs`, the `recreate_swapchain` branch of `frame`). So the stored rectangle
  comes from the same `swapchain_extent()` that `draw` used to read, and it is the same
  rectangle.
- *Cause.* A bug that predates this plan, in `create_swapchain` (`image.rs`), and that occurs
  only under Wayland. A Wayland surface reports `current_extent` as `u32::MAX`, which means "the
  application chooses". The code then uses the `width` and `height` it is given, and the player
  passes `config.resolution`, the design resolution, and not the window's size. The fullscreen
  window is 1920x1080 and the swapchain stays 800x600. `letterbox` of 800x600 into 800x600 is the
  identity, and the compositor places the 800x600 image in the corner. On X11 and Windows the
  surface reports its size and the letterbox works. The README's claim that the scene is
  letterboxed "whatever the real surface size is" does not hold under Wayland.
- *Outside this plan.* The fix is to give `VulkanContext::new` and `recreate_swapchain` the
  window's physical inner size and use it as the requested extent. `config.resolution` would then
  be used only as the design resolution. That is its own change, made separately, and run B does
  not wait for it. Under XWayland the surface reports its size, so run B can be done there now
  (see the setup below).

**Run C** had not been started.

#### Human checks

These checks need a person at the window. Step 6, and with it the manual checks of Steps 4 and 5,
is done once every box is ticked and the results are written into this Resolution. Then mark the
step `[DONE]`. Every box is now ticked, and the results are under "Result of the human checks"
below.

**Setup.** The player reads `config.toml` from the directory it is started in, the repository
root. That file is a gitignored working copy. Save yours first, then copy the module's config
there and point `app_folder` at `target/debug`:

```bash
cp config.toml config.toml.mine                      # restore it when finished
cp surge-modules/surge-mod-text/config.toml config.toml
# edit [startup_app].app_folder to "target/debug"
cargo build --features validation_layers
RUST_LOG=info cargo run -p surge-player --features validation_layers
```

The build must include the fix above (`shaderDemoteToHelperInvocation` in `device.rs`).

For every **fullscreen** run, on a Wayland session, start the player through XWayland, so that the
swapchain has the size of the screen:

```bash
env -u WAYLAND_DISPLAY RUST_LOG=info cargo run -p surge-player --features validation_layers
```

With `WAYLAND_DISPLAY` unset, winit falls back to X11, which XWayland provides through `DISPLAY`.
Set the desktop scale to 100% for these runs. At any other scale the compositor resizes the X11
window's image, and single pixels can no longer be judged. Windowed runs can use either command.

Every run uses the validation layers. A layer message is logged as `Vulkan warning (..)` or
`Vulkan error (..)`. Any such message is a failure, unless it also appears on `e0b5f20`, the commit
before Step 4, in which case record it as already there. Press Space to freeze the scroll and the
drift, and use a screen magnifier, or a screenshot at 100% zoom, to judge single pixels.

**A. `surge-mod-text`, windowed** (`windowed = true`, 800x600, so one design pixel is one window
pixel and every clip edge falls exactly on a pixel centre). Checks A.1 to A.5 passed in the first
pass. The fix changes no pixel, so only A.6 is repeated:

- [x] A.1. No text and no part of the face is drawn on or outside either red frame, at any moment
      of the scroll or the drift.
- [x] A.2. Each of the six uppercase, digit and punctuation lines is drawn correctly the first time
      it scrolls in through the bottom edge: no blank, garbled or partial glyphs.
- [x] A.3. At the top and bottom edges the cut is one straight horizontal line across neighbouring
      glyphs, and it does not move or flicker while the text scrolls. The same holds for the
      vertical cut at the right edge, on the three lines that are too wide.
- [x] A.4. The cut sits right against the inner edge of the frame on all four sides of both
      rectangles, with no gap of background between them and no overlap.
- [x] A.5. The face is cut by all four edges of its frame in turn as it drifts.
- [x] A.6. No validation message, from start-up to closing the window.

**B. `surge-mod-text`, fullscreen through XWayland** (`windowed = false` in the root
`config.toml`, started with the second command of the setup). On a 1920x1080 monitor, the
following is what a correct run looks like. The scale is `min(1920/800, 1080/600) = 1.8`, so the
scene is 1440x1080 with a bar 240 pixels wide on the left and on the right, and none at the top or
bottom. On another monitor, record its resolution and work the numbers out the same way. The
resolution must not be a whole multiple of 800x600, and the aspect ratio must not be 4:3.

Monitor resolution used: 1920x1080

Run on 2026-12-20, from the repository root, with the root `config.toml` being the module's config
with `windowed = false` and `app_folder = "target/debug"`. The commands were these, with the
output of the second, both stdout and stderr, captured to a file:

```bash
cargo build --features validation_layers
env -u WAYLAND_DISPLAY RUST_LOG=info cargo run --features validation_layers --bin surge-player
```

- [x] B.1. The image is letterboxed: a bar on each of two opposite sides, in the clear colour, and
      the scene keeps its 4:3 shape and is centred. If the scene sits in the top-left corner at
      800x600 instead, the player did not run through X11; check the command.
- [x] B.2. The observations A.1, A.2, A.3 and A.5 hold again at this scale. For A.2, watch the
      first pass after start-up: every start begins with an empty glyph cache.
- [x] B.3. On every side of both rectangles, the cut lines up with the inner edge of the red frame
      to within one pixel. The frame bars are scaled by the GPU, through the projection and the
      viewport. The clip edges are scaled on the CPU by `clip_bounds_to_window`. This check is the
      only one that compares the two, and the windowed run cannot, because there both are the
      identity. On 1920x1080, a design coordinate `d` lands at window pixel `1.8 d + 240` across
      and `1.8 d` down. The edges land between pixel centres, so the expected result is exact:

      | Edge | Design | Window | Last frame pixel | First or last content pixel |
      |------|--------|--------|------------------|-----------------------------|
      | Text, left | x 40.5 | 312.9 | column 312 | column 313 |
      | Text, right | x 400.5 | 960.9 | column 961 | column 960 |
      | Face, left | x 460.5 | 1068.9 | column 1068 | column 1069 |
      | Face, right | x 760.5 | 1608.9 | column 1609 | column 1608 |
      | Both, top | y 230.5 | 414.9 | row 414 | row 415 |
      | Both, bottom | y 530.5 | 954.9 | row 955 | row 954 |

      Pixel numbers count from 0 at the top-left corner of the screen. Where text or the face
      reaches the edge, judge each side on a frozen frame. A strip of background between the
      content and the red bar is a gap. Content pixels on top of the red bar are an overlap. One
      pixel either way is within the tolerance §3.4 explains. More than one pixel is a failure,
      and its pattern says where the fault is. An error that grows from left to right, or from top
      to bottom, means the scale is wrong. The same error on every edge in the same direction
      means the offset is wrong. Either way `clip_bounds_to_window` disagrees with the viewport.
- [x] B.4. No validation message. The captured log covers the run from start-up to `Vulkan
      cleanup complete`. Every log line in it is at the info level, and none contains `Vulkan
      warning` or `Vulkan error`. It shows `VK_LAYER_KHRONOS_validation` loaded, so the layers
      were active, and `VK_KHR_xlib_surface` among the instance extensions, so the run went
      through X11.

**C. The other checked-in modules, the outstanding manual checks of Steps 4 and 5.** None of them
sets a clip, so this checks that items with no clip render as before. For each module, copy its
`config.toml` to the root as in the setup, with `app_folder = "target/debug"`. Run it once
windowed and once with `windowed = false` through XWayland. The fullscreen run shows that `draw`
letterboxes from the rectangle stored in `new`. "As before" means as on `e0b5f20`. If in doubt,
build that commit in a scratch worktree and run it next to this one.

- [x] C.1. `surge-mod-default`: the depth, alpha-blending, motion and animation sprites look as
      before, letterboxed when fullscreen. No validation message.
- [x] C.2. `surge-mod-2048`: the board, the pieces, the button and the text look as before,
      letterboxed when fullscreen, and the game plays. No validation message.
- [x] C.3. `surge-mod-stress`: the grid of faces fills the letterboxed area and scrolls. No
      validation message.

**Record** in this Resolution: the monitor resolution of run B, one line per box above, and any
validation message with the commit it first appears on. Then restore your config with
`mv config.toml.mine config.toml`.

#### Result of the human checks (2026-12-20)

Every check of runs A, B and C passed. Run B used a 1920x1080 monitor, through XWayland, so the
letterbox scale was 1.8 with a bar of 240 pixels on the left and on the right.

- **Nothing bleeds, and hidden glyphs are correct.** No text and no part of the face was drawn on
  or outside either frame, windowed or fullscreen (A.1, B.2). The six lines that start below the
  rectangle were drawn correctly the first time they scrolled in, in both runs (A.2, B.2). The face
  was cut by all four edges of its frame in turn (A.5, B.2).
- **The cut edge is straight and steady.** At the top, bottom and right edges the cut was one
  straight line across neighbouring glyphs and did not move or flicker while the text scrolled, in
  both runs (A.3, B.2). Windowed, it sat right against the inner edge of the frame on every side,
  with no gap and no overlap (A.4).
- **The fullscreen cut lines up with the frame.** At scale 1.8 with the 240 pixel offset, the cut
  lined up with the inner edge of the frame of sprites to within one pixel on every side of both
  rectangles (B.3). `clip_bounds_to_window` on the CPU agrees with the projection and the viewport
  on the GPU.
- **Items with no clip render as before.** `surge-mod-default`, `surge-mod-2048` and
  `surge-mod-stress` looked as on `e0b5f20`, windowed and fullscreen, and were letterboxed when
  fullscreen (C.1 to C.3). So `draw` letterboxes correctly from the rectangle stored in `new`.
  This closes the manual checks of Steps 4 and 5.
- **Validation.** The only validation message in any run was the `DemoteToHelperInvocation` error
  of the first pass. It first appears on `256ea43` (Step 4) and is fixed in `86be451`. With the
  fix, no run logged a `Vulkan warning` or a `Vulkan error` (A.6, B.4, C.1 to C.3).

#### Measurement

Frame time of `surge-mod-stress` after Steps 4 and 5, on `88a0341`, with the setup of the Step 1
baseline: 50,000 sprites, 800 x 600 windowed, vsync and FPS cap off, release builds, 45 s per run,
same hardware and driver. Each build was run twice. As a control, the baseline commit `88c403a`
was rebuilt in a scratch worktree and measured again in the same session.

| Build | Commit | fps | Mean | Worst (range over windows) |
|-------|--------|-----|------|----------------------------|
| Staged release binary | `88c403a`, Step 1 | 877–903 | 1.11–1.14 ms | 1.20–15.78 ms |
| Staged release binary | `88c403a`, control | 871–898 | 1.11–1.15 ms | 1.20–10.62 ms |
| Staged release binary | `88a0341` | 820–867 | 1.15–1.22 ms | 1.20–12.44 ms |
| Dev mode, after warm-up | `88c403a`, Step 1 | 147–153 | 6.55–6.84 ms | 7.29–10.87 ms |
| Dev mode, after warm-up | `88c403a`, control | 150–154 | 6.51–6.67 ms | 7.69–10.37 ms |
| Dev mode, after warm-up | `88a0341` | 135–141 | 7.10–7.39 ms | 7.91–11.35 ms |

The dev-mode rows leave out the first five windows of each run, as Step 1 asks. Dev mode now
settles after three or four windows.

The control matches the Step 1 baseline, so the difference comes from the change and not from the
machine. In the staged binary the typical mean goes from about 1.12 ms to about 1.17 ms, 0.05 ms or
4 to 5 percent, for the larger record, the cull comparison, the varying and the test. In dev mode it
goes from about 6.63 ms to about 7.30 ms, 0.67 ms or about 10 percent. That is more than the extra
byte per sprite on the wire suggests on its own. The cause was not investigated in this step. The
early depth cost is not measured (§3.7).

The rustdoc of `InstanceInfo::clip`, `TextRun::clip` and `draw_text_clipped` already pointed to
`ClipRect` from Steps 1 and 2. `cargo test --workspace --no-fail-fast` passes and
`cargo clippy --workspace --all-targets` reports no warnings. `cargo fmt --check` reports only the
diff in `surge-mod-stress/src/lib.rs` that Step 5 recorded.

## 5. Self-critique

- **The part that matters most is the part no test covers.** Every automated test here checks a
  CPU helper or a struct layout. Whether the shader discards the right pixels is verified by
  looking at a window in Step 6. The engine has no frame capture and no GPU test, so a regression
  in the shader comparison would pass CI. The `offset_of!` assertions pin the Rust record to
  offsets copied by hand from the GLSL. They catch a field moved on the Rust side. They do not
  catch `clip` and `subtexture_data`, two fields of the same type, swapped in the GLSL alone,
  because nothing reads the shader's layout back.
- **No automated check sees what the validation layers see.** The `discard` added in Step 4
  needed a device feature that was not enabled, and this was found only at the first manual run
  with the layers. The build compiles the shaders but never creates a shader module, and the stress
  measurement used release builds without the layers. A change to a shader can need a new device
  feature, and nothing short of a run with the layers shows it.
- **The player now computes the viewport transform twice.** The GPU maps design pixels to window
  pixels through the projection and the viewport, and `clip_bounds_to_window` repeats that mapping
  on the CPU. The two must agree, and nothing but the stored letterbox rectangle ties them
  together. A mistake in the CPU copy is invisible in a window, where the mapping is the identity,
  and shows only in fullscreen with a letterbox. The unit tests of Step 3 pin the function to
  `letterbox` and `window_to_design`. That the shader then uses it correctly is checked by eye in
  Step 6.
- **A clip edge and a quad edge can differ by a pixel.** Clip rectangles agree with each other
  exactly. A clip edge and the edge of a quad at the same design coordinate do not have to, where
  that edge falls on a pixel centre (§3.4). A sprite clipped to its own bounds can lose a row or a
  column there. Whole-pixel coordinates at the design resolution are safe. Under a fractional
  letterbox scale no coordinate is.
- **The stored letterbox depends on a rule kept elsewhere.** It is valid only because the player
  rebuilds the databases with the swapchain. A change that kept a database across a swapchain
  rebuild would leave the viewport and every clip rectangle at the old size, where `draw` today
  would have followed the new one.
- **`ClipRect` and `SubTextureInfo` have different shapes.** The SDK now has one rectangle type
  with `origin` and `extent` and one with `min` and `max`. A module that holds a panel as a
  position and a size writes `max: position + size` at every use.
- **The glyph cull has a trap that only review catches.** Placed one statement too early in
  `add_text_run`, it leaves atlas cells reserved and never written, and the result shows only when
  text scrolls into view (§3.5). No automated test covers it.
- **The text pipeline's cost is not measured, and neither is the early depth cost.**
  `surge-mod-stress` fills the sprite budget and has no text. The discard and the varying in
  `font.frag` are assumed cheap on the strength of the sprite measurement. The module also draws a
  single layer with no overlap, so what the `discard` takes away from the early depth test is not
  measured for either pipeline (§3.7). A scene with many opaque layers is where it would show.
- **Culled glyphs still fill the atlas.** A long clipped text rasterizes every glyph it contains,
  visible or not, into one fixed page with no eviction. A module that leans on the clip rectangle
  instead of trimming its text can overflow the atlas with glyphs nobody has seen.
- **Every instance pays for a feature most do not use.** 16 bytes on each record, clipped or not.
  A table of rectangles indexed by a `uint` would keep the sprite record at 112 bytes, since the
  index fits in its existing tail padding. The font record has no tail padding, so there the index
  would grow the record to the same 112 bytes and save nothing. It was not chosen: it needs a
  second buffer, a second address in the push constants and deduplication of rectangles on the
  CPU, to save 16 bytes on one of the two records, which is rewritten every frame anyway. If
  instance counts reach the point where the buffer write shows in a profile, this is the first
  thing to revisit.
- **`gl_ClipDistance` was not weighed.** §3.0 compares the fragment test with a scissor and with
  clamping the quad. It leaves out user clip distances: four `gl_ClipDistance` outputs of the
  vertex shader make the rasterizer cut the quad, with no `discard`, so the fragment shader keeps
  its early depth write and has no constraint on where it samples. It needs the optional
  `shaderClipDistance` device feature, which the player does not enable today. The precision of its
  edge is left to the implementation, so it cannot give the exact agreement between instances that
  the `gl_FragCoord` test gives (§3.4). It is recorded here as a gap in the comparison, not as a
  recommendation.
- **The edge is hard.** A clip edge that moves at a sub-pixel speed steps from pixel to pixel. For
  a scroll area with an opaque frame that is invisible. For a clip used as a reveal effect over a
  gradient it is not.
- **It breaks every `InstanceInfo` literal.** In this repository that is a mechanical edit. For a
  module kept elsewhere it is a compile error on upgrade, and so will be the next field. A builder
  or a `Default` impl would end that; it is left out because it is a separate API decision (§6.3).
- **Text gets a second method instead of a parameter.** `draw_text` and `draw_text_clipped` is the
  start of a combinatorial family if text gains more per-run options. It is chosen to leave seven
  call sites alone, which is a weak reason.
- **Culling helps the budget and little else.** The module still builds, and in dev mode still
  sends, everything it submits. A module with a very long list should cut it down itself before
  submitting; the clip rectangle is for the partial rows at the edges. The dropped-glyph count in
  the budget warning can also include glyphs the clip would have culled (§3.5).
- **One rectangle only.** Nested regions are intersected by the module. That is simple and it means
  every module with nested scrolling writes the same small stack.
- **It does not make translucent panels over text work.** Text is still drawn after all sprites and
  a transparent texel still writes depth. Clipping removes one reason modules abuse depth writes
  to hide text; it does not fix the ordering.

## 6. Open decisions

Proposed defaults that the author has not confirmed. Items 2, 4 and 6 are the exception: the author
settled them, 4 and 6 are rows 3 and 4 of §3.0, and all three stay here, under their old numbers,
with the alternative that was rejected.

1. **Text API.** Proposed: add `draw_text_clipped`, keep `draw_text` unchanged. Alternative: give
   `draw_text` a sixth argument, `clip: Option<ClipRect>`, and update its seven call sites.
2. **Where the demonstration lives.** Settled in Step 6: both in `surge-mod-text`, which now loads
   two textures and is no longer a text-only module. The frame of sprites that Step 6 draws around
   the text rectangle needs a texture in that module anyway. Rejected: the text part in
   `surge-mod-text` and the sprite part in `surge-mod-default`.
3. **A `Default` or builder for `InstanceInfo`.** Proposed: not in this plan. Alternative: add it
   in Step 1, so this is the last field that breaks every literal.
4. **Field shape of `ClipRect`.** Settled: `min` and `max` (§3.0, row 3). Rejected: `origin` and
   `extent`, matching `SubTextureInfo`. With them the far edge is rebuilt as `origin + extent`
   after every `intersect`, so an item clipped by `outer` and one clipped by
   `outer.intersect(&inner)` are not guaranteed the same edge.
5. **Non-finite clip values.** Proposed: treat as an empty rectangle, so the item is hidden.
   Alternative: treat as no clip and log a warning.
6. **What the fragment test compares.** Settled: `gl_FragCoord.xy` against the rectangle in window
   pixels (§3.0, row 4). Rejected: an interpolated design-space position against the rectangle in
   design pixels. It needs no mapping on the CPU and no stored letterbox, but each instance
   interpolates the position on its own, so a pixel centre on a clip edge can go either way per
   instance.
