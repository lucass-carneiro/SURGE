# Clip rectangles for sprites and text runs

**Status:** Draft. The two structural decisions in §3.0 were settled with the author. The items in
§6 are proposed defaults that are deliberately left open for review before Step 0 starts. No code
has been written.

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
whole frame (`sprite_database/mod.rs:750`, `font_database/mod.rs:783`).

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
| 1 | How the renderer cuts | **A rectangle per instance, tested in the fragment shader** | Each database keeps its single draw call. The cut is exact at any scale and any letterbox, because it is evaluated per pixel in design space. A discarded fragment writes neither colour nor depth. It keeps working if sprites are ever rotated, which clamping the quad in the vertex shader would not. A Vulkan scissor per group of instances would split each database's one draw into many, round the rectangle to whole window pixels on the CPU, and tie batching to submission order. |
| 2 | How a module states it | **A field on each item** | The canvas is stateless today: every call carries everything it needs. A `set_clip` on the canvas would add hidden state to the trait, and the dev-mode proxy would have to resolve it into per-item rectangles anyway, because sprites and text runs travel in separate lists (`CanvasOps`, `wire.rs:52`). |

### 3.1 The data path

```
MODULE
  InstanceInfo { .., clip: Some(ClipRect { origin, extent }) }   canvas.add_instance
  canvas.draw_text_clipped(&shaped, origin, anchor, color, z, clip)
        └─► TextRun { .., clip: Some(..) }                        canvas.add_text_run

WIRE (dev mode)
  CanvasOps.instances / .text_runs carry the new field; WIRE_VERSION bumped.

PLAYER
  add_instance / add_text_run
      clip_bounds(Option<ClipRect>) -> vec4 (min_x, min_y, max_x, max_y)     pure
      skip the instance if its quad lies wholly outside the bounds          pure
      write the vec4 into InstanceRecord.clip

GPU
  vertex:    design_pos = (model * vertex).xy      -> varying, interpolated
             clip       = instance_record.clip     -> varying, flat
  fragment:  if design_pos is not inside clip: discard
```

### 3.2 `ClipRect` (`surge-sdk`)

```rust
pub struct ClipRect {
    pub origin: Vector2<f32>,   // top-left, design pixels, y-down
    pub extent: Vector2<f32>,   // width and height, design pixels
}

impl ClipRect {
    pub fn intersect(&self, other: &ClipRect) -> ClipRect;
}
```

- The space is the one sprites are placed in and the cursor is reported in.
- The naming follows `SubTextureInfo` (`origin`, `extent`). Unlike it, the values are `f32`,
  because a clip edge does not have to sit on a whole pixel.
- The rectangle is half-open: a point is inside when `min <= p < max`. Two regions that share an
  edge then never both draw the pixel on it and never leave a gap.
- An empty rectangle (an extent of zero or less on either axis) clips everything. `intersect` of
  two rectangles that do not overlap returns an empty one.
- A scroll area inside another scroll area is `outer.intersect(&inner)`, computed by the module.

### 3.3 The instance record and the "no clip" encoding

Both records gain one `vec4 clip` holding `(min_x, min_y, max_x, max_y)`:

| Record | Today | With `clip` |
|--------|-------|-------------|
| Sprite `InstanceRecord` | mat4, vec4, vec4, uint: 100 bytes, padded to **112** | mat4, vec4, vec4, **vec4**, uint: 116 bytes, padded to **128** |
| Font `InstanceRecord` | mat4, vec4, vec4: **96** | mat4, vec4, vec4, **vec4**: **112** |

In the sprite record the new field goes before `material`, so the `uint` stays last and the struct
keeps a single run of tail padding. Both layouts are `std430` on the GLSL side and
`#[repr(C, align(16))]` on the Rust side.

One pure function, `clip_bounds`, turns `Option<ClipRect>` into the four floats:

- `None` becomes the largest finite rectangle (`f32::MIN` to `f32::MAX` on both axes). Infinities
  are avoided because GLSL does not promise how they compare.
- A rectangle with any non-finite component becomes an empty rectangle. A bad value then hides the
  item instead of silently disabling the clip.
- An empty rectangle is passed through and discards every fragment.

Every instance carries a rectangle, clipped or not, so the shaders have no branch on "is there a
clip".

### 3.4 The shaders

Vertex shader, both pipelines. The design-space position is the model transform alone: the view
matrix is built with the eye at the origin (`make_view`, `render_common.rs:40`) and does not move
x or y.

```glsl
layout(location = N)   out vec2 design_pos;
layout(location = N+1) flat out vec4 clip;

vec4 world = instance_record.model * vec4(positions[gl_VertexIndex], 1.0f);
gl_Position = proj * view * world;
design_pos  = world.xy;
clip        = instance_record.clip;
```

Fragment shader, both pipelines, before sampling:

```glsl
if (!(all(greaterThanEqual(design_pos, clip.xy)) && all(lessThan(design_pos, clip.zw)))) {
    discard;
}
```

The test is written as "keep if inside" and negated. A NaN in either operand makes every
comparison false, so the fragment is discarded. Written the other way round ("discard if
outside"), a NaN would draw unclipped.

`design_pos` is interpolated across a quad under an orthographic projection, so it is exactly
linear, and it is evaluated at pixel centres. The clip edge therefore lands on the window's pixel
grid: a hard edge, the same quality a scissor would give, with no rounding done on the CPU.

### 3.5 Culling on the CPU

An instance whose quad lies wholly outside its clip rectangle would be discarded fragment by
fragment. The player skips it instead, before writing the record:

- A sprite's quad is `position` to `position + scale`. A negative scale is legal, so the bounds are
  the min and max of the two corners.
- A glyph's quad is known after the glyph cache lookup (`glyph_quad`, `glyph_cache.rs:137`).

This is a pure function of two rectangles, tested without a GPU. It matters for the per-frame
instance budgets more than for fill rate: a module that submits a long list or a long text and lets
the clip rectangle select the visible part spends budget only on what can be seen.

It does not reduce the work of the module, of the dev-mode wire, or of glyph rasterization. A glyph
is rasterized into the atlas before its quad is known, so a culled glyph still costs a cache entry
the first time it appears.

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
`clip: None`: three in `surge-mod-2048`, two in `surge-mod-default`, and the test fixtures in
`surge-sdk` (`sprite.rs`, `proxy.rs`, `wire.rs`, `dev.rs`). A module outside this repository fails
to compile until it adds the field, which is the intended signal.

`draw_text` keeps its five arguments and forwards to the same code with `None`. It has seven call
sites, and none of them wants a clip. Whether to change its signature instead is §6.1.

The clip applies to a whole text run. A run is one line in one style, so this is the natural grain,
and it keeps `TextRun` at one rectangle regardless of glyph count.

### 3.7 What it costs

- **GPU memory and upload.** 16 bytes more per instance in both databases: 112 to 128 for sprites,
  96 to 112 for glyphs. The instance buffers are rewritten in full each frame, so this is 14 to 17
  percent more bytes written per frame.
- **Dev-mode wire.** One byte per sprite and per run when there is no clip; 17 bytes when there is.
- **Fragment shader.** One comparison and a possible `discard` per fragment. A shader that can
  discard gives up early depth testing. Both pipelines blend and draw few overlapping layers, so
  this is expected to be unmeasurable, and the last step measures it instead of assuming.

## 4. Implementation plan

Each step compiles and is testable on its own. No step needs a GPU or a window: the logic that
faces the GPU is kept in pure helpers. Tests go in files separate from the module code.

### Step 0: `ClipRect` (`surge-sdk`, no GPU)

Add `ClipRect` with `intersect` in a new module next to `sprite.rs`, re-exported from `lib.rs`.
Derive `Debug`, `Clone`, `Copy`, `PartialEq`, `Serialize`, `Deserialize`. Nothing uses it yet.

**Verification:** unit tests for `intersect`: overlapping, nested, touching at an edge (empty),
disjoint (empty), and an operand that is already empty. A postcard round-trip test.

### Step 1: The field on `InstanceInfo` and `TextRun`; wire bump (`surge-sdk`, modules)

Add `clip: Option<ClipRect>` to both structs. Bump `WIRE_VERSION` by one from its value at the time
the step lands. Add `clip: None` to every literal listed in §3.6 and to the `TextRun` literals
(`shaping.rs`, the fixtures in `proxy.rs`, `wire.rs`, `remote_app.rs` and
`tests/text_run_round_trip.rs`). The player ignores the field, so nothing is clipped yet.

**Verification:** the existing `InstanceInfo` and `TextRun` round-trip tests and the `CanvasOps`
round-trip test in `wire.rs` are extended so at least one sprite and one run carry `Some(..)`. The
headless reload test in `surge-player` still passes at the new wire version.
`cargo test --workspace` green.

### Step 2: `draw_text_clipped` (`surge-sdk`, no GPU)

Add `draw_text_clipped` to `TextCanvasExt`. `draw_text` and the new method share one private
function that takes `Option<ClipRect>`.

**Verification:** a test in `surge-sdk/tests/shaping.rs` that `draw_text` emits a run with
`clip: None` and `draw_text_clipped` emits the same glyphs with the given rectangle.

### Step 3: Pure clip helpers (`surge-core`, no GPU)

Add to `render_common.rs`: `clip_bounds(Option<ClipRect>) -> Vector4<f32>` (§3.3) and the cull test
of §3.5, taking a quad's position and scale and the four bounds. Nothing calls them yet.

**Verification:** in `render_common_tests.rs`: `None` gives the largest finite rectangle; a normal
rectangle gives `(origin, origin + extent)`; a NaN or an infinity in any component gives an empty
rectangle; a zero or negative extent stays empty. For the cull test: a quad inside, straddling an
edge, touching an edge from outside, fully outside on each of the four sides, and a quad with
negative scale.

### Step 4: Sprite pipeline (`surge-core`)

Add `clip` to the sprite `InstanceRecord` and to `sprite.vert`, pass `design_pos` and `clip` to
`sprite.frag`, and add the discard. `add_instance` fills the field through `clip_bounds` and skips
an instance the cull test rejects.

**Verification:** `gpu_struct_layout_matches_glsl` is updated to 128 bytes and gains
`offset_of!` assertions for every field, so a field in the wrong position fails the test and not
only a wrong total size. The build compiles the GLSL (`build.rs` fails hard otherwise). Manual,
with `--features validation_layers`: the checked-in modules render as before, with no validation
message.

### Step 5: Font pipeline (`surge-core`)

The same change for the font `InstanceRecord`, `font.vert` and `font.frag`. `add_text_run` computes
the bounds once per run and applies the cull test per glyph after the cache lookup.

**Verification:** the font `gpu_struct_layout_matches_glsl` is updated to 112 bytes with
`offset_of!` assertions. Manual, with validation layers: `surge-mod-text` renders as before.

### Step 6: Demonstration, measurement, docs

Show both paths on screen in a checked-in module (which one is §6.2): a column of text lines that
scrolls behind a fixed clip rectangle, so glyphs are visibly cut mid-height at the top and bottom
edges, and a sprite larger than its clip rectangle. Run at a window size that is not the design
resolution, so the cut is seen under a fractional letterbox scale.

Record in this step's Resolution: that the cut edge is straight and stable while scrolling, that
nothing bleeds outside the rectangle, and the frame time of one module before and after Steps 4
and 5 with vsync off. Document the `clip` field where `InstanceInfo` and `draw_text` are described.

**Verification:** the observations above, by a human at the window. `cargo test --workspace` green.

## 5. Self-critique

- **The part that matters most is the part no test covers.** Every automated test here checks a
  CPU helper or a struct layout. Whether the shader discards the right pixels is verified by
  looking at a window in Step 6. The engine has no frame capture and no GPU test, so a regression
  in the shader comparison would pass CI. The `offset_of!` assertions narrow the most likely
  mistake, a record that disagrees with the GLSL, and nothing more.
- **Every instance pays for a feature most do not use.** 16 bytes on each record, clipped or not.
  A table of rectangles indexed by a `uint` would keep the sprite record at 112 bytes, since the
  index fits in its existing tail padding. It was not chosen: it needs a second buffer, a second
  address in the push constants and deduplication of rectangles on the CPU, to save 16 bytes on a
  record that is rewritten every frame anyway. If instance counts reach the point where the buffer
  write shows in a profile, this is the first thing to revisit.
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
  submitting; the clip rectangle is for the partial rows at the edges.
- **One rectangle only.** Nested regions are intersected by the module. That is simple and it means
  every module with nested scrolling writes the same small stack.
- **It does not make translucent panels over text work.** Text is still drawn after all sprites and
  a transparent texel still writes depth. Clipping removes one reason modules abuse depth writes
  to hide text; it does not fix the ordering.

## 6. Open decisions

Proposed defaults that the author has not confirmed.

1. **Text API.** Proposed: add `draw_text_clipped`, keep `draw_text` unchanged. Alternative: give
   `draw_text` a sixth argument, `clip: Option<ClipRect>`, and update its seven call sites.
2. **Where the demonstration lives.** Proposed: the text part in `surge-mod-text`, the sprite part
   in `surge-mod-default`. Alternative: both in `surge-mod-text`, which would then load a texture
   and stop being a text-only module.
3. **A `Default` or builder for `InstanceInfo`.** Proposed: not in this plan. Alternative: add it
   in Step 1, so this is the last field that breaks every literal.
4. **Field shape of `ClipRect`.** Proposed: `origin` and `extent`, matching `SubTextureInfo`.
   Alternative: `min` and `max`, which is what the shader consumes and what `intersect` computes
   internally.
5. **Non-finite clip values.** Proposed: treat as an empty rectangle, so the item is hidden.
   Alternative: treat as no clip and log a warning.
