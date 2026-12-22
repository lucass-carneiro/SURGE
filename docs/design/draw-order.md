# Draw order: sprites and text in submission order

**Status:** Design settled. Every row of §3.0 was confirmed by the author on 2026-12-21, and no
decision is open. No code has been written.

---

## 1. What is being implemented

The order in which a module submits its sprites and text runs becomes the order in which they are
drawn. An item submitted later is blended over an item submitted earlier, whether each is a sprite
or a text run.

- The player records the order of `add_instance` and `add_text_run` calls across both databases
  and draws in that order, switching between the sprite pipeline and the font pipeline as often as
  the order asks.
- The dev-mode wire carries one ordered list of draws in place of a list of sprites and a list of
  text runs.
- `z` is removed from `InstanceInfo`, `TextRun`, `draw_text` and `draw_text_clipped`.
- The depth test, the depth write and the depth buffer itself are removed.

Out of scope, on purpose:

- Sorting in the engine: a sort key, layers, or a `z` that orders items. A module that builds its
  scene out of order sorts it before it submits.
- One pipeline for sprites and glyphs, which would draw any order in a single call (§5).
- Occlusion per pixel. If a later feature needs a depth buffer, it comes back as that feature's
  own attachment.
- Blend modes per item, and premultiplied alpha.
- The instance records. Each still holds a full model matrix.
- Budgets and clip rectangles. Both work as they do today.

## 2. What problem it solves

Today the frame is drawn by two rules that work against each other.

- **All sprites, then all text.** `frame()` calls `sprite_database.draw()` and then
  `font_database.draw()` (`surge-player/src/lib.rs:250`). Each is one instanced draw call over
  everything the module submitted to that database (`sprite_database/mod.rs:802`,
  `font_database/mod.rs:828`).
- **A depth buffer.** Both pipelines test depth with `GREATER_OR_EQUAL` and write it
  (`sprite_database/mod.rs:437`, `font_database/mod.rs:477`). `z = 0` is the front and `z = 1` the
  back. Every fragment that passes the clip test writes depth, whatever its alpha.

Both pipelines also blend alpha, and alpha blending is only correct when the thing behind is
already in the framebuffer. A depth buffer cannot provide that. It can only stop a fragment from
being drawn. The results:

1. **Text can never be seen through a sprite.** A translucent panel in front of a line of text is
   drawn before the text. The text then fails the depth test over the panel's whole rectangle and
   is gone. With the panel behind the text, the text is drawn over it at full strength. No `z`
   gives "text, dimmed by the panel".
2. **A sprite cuts text by its rectangle, not by its shape.** Text behind a sprite with rounded or
   transparent corners is cut along the sprite's quad, because the transparent texels wrote depth.
3. **A sprite cuts other sprites the same way.** A sprite that is submitted first and lies in
   front of a later one leaves a hole the shape of its quad in the later one. The hole shows the
   clear colour, or whatever was drawn before both.
4. **A fade cannot cover text.** A quad whose alpha goes from 0 to 1 over the scene either hides
   the text at once or never touches it.

A module can avoid case 3 by submitting sprites back to front, at which point the depth buffer does
nothing for it. It cannot avoid cases 1, 2 and 4: where text goes in the frame is not its choice.

Any module with a user interface meets these: a dialog that dims what is behind it, a tooltip over
a label, a button with a caption on a panel over a scene with text in it, a fade between screens.

## 3. Design overview

### 3.0 The settled decisions

| # | Decision | Choice | Rationale |
|---|----------|--------|-----------|
| 1 | What orders the frame | **Submission order, across sprites and text** | One rule, and the one alpha blending needs. It costs no sort and no state in the module API: the order is the order of the calls. Rejected: `z` as a stable sort key. It keeps the module API, but it needs a sort every frame, and a module with many distinct `z` values would need an index indirection in both vertex shaders, or a second copy of every record, to avoid one draw call per item. Rejected: keeping the depth buffer and discarding fragments with zero alpha. A partly transparent texel, such as an anti-aliased edge, a glyph edge or a translucent panel, would still write depth, and a module would have to keep `z` and submission order in agreement. |
| 2 | How the player draws it | **Spans: one instanced draw per run of consecutive items of one kind** | Both databases, both pipelines and both instance buffers stay as they are, and no shader changes. A record is still written once, straight into the mapped buffer, at the slot its submission order gives it. A run of consecutive sprites is then a contiguous range of the sprite buffer, and a draw call can start at any instance (§3.3). |
| 3 | How the dev wire carries the order | **One list, `draws: Vec<DrawOp>`** | The order cannot disagree with the items, because it is the list. Rejected: the two lists of today plus a list of run lengths. A module with sprites only would pay nothing for it, but the player would have to check that the lengths add up, and a mismatch would be a new way for a module to fault. |
| 4 | What happens to `z` and the depth buffer | **Both are removed** | With row 1 neither has a job. A `z` that the engine ignores would be a field every module has to fill in and a question every reader has to ask. |
| 5 | Where the demonstration lives | **`surge-mod-text`** | It already loads a font, a white texture for tinted panels and a sprite with transparent corners. Rejected: a new module, which would keep `surge-mod-text` to two subjects at the price of one more module to maintain. Rejected: `surge-mod-default`, which would need a font and is the module the reload test builds. |
| 6 | How the cost of spans is measured | **A second mode of `surge-mod-stress`, switched by a key** | It follows every k-th sprite with a one-glyph text run, so the number of spans can be set while the number of sprites stays fixed. It needs a font in that module's assets and a `max_glyphs` in its config. Rejected: no measurement, which leaves the cost an estimate until a module complains. |
| 7 | Where `Canvas` lives | **`surge-player`, where it is today** | Only `DrawOrder` goes into `surge-core`. Rejected: moving `Canvas` into `surge-core`, next to the two databases whose call order it has to respect. It would put the module-facing trait implementation in the renderer crate for the sake of one comment. |
| 8 | Who binds the viewport and the scissor | **Every `draw_span`** | A span can then be drawn without knowing what was drawn before it. Rejected: once per frame in `Canvas::draw`, which saves two commands per span and makes `draw_span` depend on its caller. |
| 9 | How often the wire version changes | **Twice: Step 1 and Step 5** | Each step that changes the encoding changes the version, so a player and a module built from any two commits either agree or refuse each other. Rejected: one bump for both, which would let builds from the commits in between disagree without noticing. |

### 3.1 The rule

Within one frame, items are drawn in the order of the module's calls to `add_instance` and
`add_text_run`. `draw_text` and `draw_text_clipped` are calls to `add_text_run`. Each item is
alpha-blended over what is already there.

- A later item covers an earlier one where they overlap. Nothing else decides it.
- A fully transparent texel leaves the pixel as it was. A partly transparent one blends.
- The glyphs of one text run are drawn in the run's order, as today.
- An item that is not drawn takes no place in the order: a sprite with a bad `texture_id`, an item
  wholly outside its clip rectangle, an item turned away by a full budget.

This is the order a module already gets inside one database: Vulkan draws the instances of one call
in instance order, and the renderer has always relied on it for sprites of equal `z`. The change is
that the same order now holds between the two databases and is no longer overridden by depth.

### 3.2 The data path

```
MODULE
  canvas.add_instance(&background)                        1
  canvas.draw_text(&label, origin, anchor, color)         2
  canvas.add_instance(&panel)            translucent      3
  canvas.draw_text(&title, origin, anchor, color)         4

WIRE (dev mode)
  CanvasOps.draws = [Sprite(background), Text(label), Sprite(panel), Text(title)]

PLAYER   Canvas { sprites, fonts, order }
  add_instance -> sprites.add_instance -> slot 0         order.push(Sprites, 0, 1)
  add_text_run -> fonts.add_text_run   -> slots 0..5     order.push(Glyphs,  0, 5)
  add_instance -> sprites.add_instance -> slot 1         order.push(Sprites, 1, 1)
  add_text_run -> fonts.add_text_run   -> slots 5..10    order.push(Glyphs,  5, 5)

GPU   one render pass, colour attachment only
  sprite pipeline   draw 6 vertices, 1 instance,  first instance 0
  font pipeline     draw 6 vertices, 5 instances, first instance 0
  sprite pipeline   draw 6 vertices, 1 instance,  first instance 1
  font pipeline     draw 6 vertices, 5 instances, first instance 5
```

### 3.3 Spans (`surge-core`)

Each database keeps appending instance records to its mapped buffer, as it does today. Its slots
therefore already are its submission order. What is missing is the order between the two
databases. A small GPU-free type records it:

```rust
pub enum DrawKind { Sprites, Glyphs }

pub struct DrawSpan { pub kind: DrawKind, pub first: u32, pub count: u32 }

pub struct DrawOrder { /* Vec<DrawSpan> */ }

impl DrawOrder {
    pub fn push(&mut self, kind: DrawKind, first: u32, count: u32);
    pub fn spans(&self) -> &[DrawSpan];
    pub fn clear(&mut self);
}
```

`push` follows three rules:

- A `count` of zero is ignored. A culled sprite between two drawn sprites does not split their
  span.
- If the last span has the same kind and ends where the new range starts, the last span grows.
- Otherwise a new span starts.

So a span is a run of consecutive items of one kind, and the spans alternate between the two kinds.
The number of spans is the number of times the module switched between sprites and text:

| What the module submits | Spans |
|-------------------------|-------|
| Sprites only | 1 |
| All sprites, then all text | 2 |
| A board, a score, the pieces, a button | 3 |
| N rows, each an icon and then a label | 2N |

A span is drawn with `cmd_draw(6, count, 0, first)`. Both vertex shaders index their record array
with `gl_InstanceIndex`, which in Vulkan counts from the draw's first instance, so neither shader
changes.

To feed `push`, the two database methods report what they wrote:

- `SpriteDatabase::add_instance` returns `Option<u32>`: the slot it wrote, or `None` when it wrote
  nothing.
- `FontDatabase::add_text_run` returns `Range<u32>`: the slots of the glyph records it wrote,
  which is empty when it wrote none.

### 3.4 Drawing a frame (`surge-core`, `surge-player`)

Each database's `draw()` does four things today: it flushes pending uploads, it binds its state, it
draws everything, and it reports the budget and resets its occupancy. It is split along those
lines:

- `prepare()` submits the pending texture or glyph uploads and flushes this frame's instance
  buffer. It is called once per frame, before the first span.
- `draw_span(first, count)` binds the pipeline, the two descriptor sets, the push constants, the
  viewport and the scissor, and issues the draw.
- `end_frame()` logs the budget warning and resets the occupancy and the dropped count.

The player's `Canvas` changes from a borrow of the two databases, built at each callback, into
their owner. It holds the `DrawOrder` next to them:

```rust
pub struct Canvas { sprites: SpriteDatabase, fonts: FontDatabase, order: DrawOrder }

impl SpriteCanvas for Canvas {
    fn add_instance(&mut self, aii: &InstanceInfo) {
        if let Some(slot) = self.sprites.add_instance(aii) {
            self.order.push(DrawKind::Sprites, slot, 1);
        }
    }

    fn add_text_run(&mut self, run: &TextRun) {
        let slots = self.fonts.add_text_run(run);
        self.order.push(DrawKind::Glyphs, slots.start, slots.end - slots.start);
    }
    // upload_texture, load_font and get_create_info forward as they do today.
}

impl Canvas {
    pub fn draw(&mut self) -> Result<(), VulkanError> {
        self.sprites.prepare()?;
        self.fonts.prepare()?;
        for span in self.order.spans() {
            match span.kind {
                DrawKind::Sprites => self.sprites.draw_span(span.first, span.count),
                DrawKind::Glyphs => self.fonts.draw_span(span.first, span.count),
            }
        }
        self.sprites.end_frame();
        self.fonts.end_frame();
        self.order.clear();
        Ok(())
    }
}
```

Three points about this code:

- **The order list lives and dies with the databases.** The player holds one `Option<Canvas>` in
  place of its two database fields, and builds a new `Canvas` wherever it builds two new databases
  today. A span can then never refer to a slot of a database that has been replaced. A frame that
  is not drawn, because the module faulted inside `update`, leaves the list and both occupancies
  as they are, as it leaves the occupancies today. The reload that clears the fault always
  replaces the canvas.
- **`sprites.prepare()` must run before `fonts.prepare()`.** The two share the context's one
  immediate command buffer. A texture upload leaves it recording until the sprite flush
  (`sprite_database/mod.rs:692`), and the glyph flush begins it again
  (`font_database/mod.rs:697`), which would throw the recorded texture copies away. The order is
  the one `frame()` has today. It is now two adjacent lines, with a comment that says why.
- **Every span binds everything.** The viewport and the scissor are the same for both databases
  and could be set once per frame. Binding them per span keeps `draw_span` free of assumptions
  about what was bound before it, at the price of two commands per span (§3.7).

`impl SpriteCanvas for SpriteDatabase` (`sprite_database/mod.rs:821`) is removed. Nothing uses it,
its two text methods are `unimplemented!()`, and a bare database cannot honour an order that spans
two databases.

### 3.5 The dev-mode wire (`surge-sdk`)

```rust
pub enum DrawOp {
    Sprite(InstanceInfo),
    Text(TextRun),
}

pub struct CanvasOps {
    pub texture_uploads: Vec<String>,
    pub font_loads: Vec<String>,
    pub draws: Vec<DrawOp>,          // replaces `instances` and `text_runs`
}
```

- `CanvasProxy::add_instance` and `add_text_run` push onto `draws`.
- `RemoteApp::apply_ops` (`surge-player/src/remote_app.rs:152`) still applies every texture upload
  and every font load first. Ids are positional and a load draws nothing, so loads need no place
  in the order. It then replays `draws` in order through the canvas, which is the same `Canvas` as
  in release mode. The order is therefore recorded by the same code in both modes.
- `WIRE_VERSION` is bumped.

### 3.6 Without `z` and without depth

**The module API.**

```rust
// Before
canvas.add_instance(&InstanceInfo { position, scale, z, texture_id, color_multiplier,
                                    subtexture_info, clip });
canvas.draw_text(&shaped, origin, anchor, color, z);
canvas.draw_text_clipped(&shaped, origin, anchor, color, z, clip);

// After
canvas.add_instance(&InstanceInfo { position, scale, texture_id, color_multiplier,
                                    subtexture_info, clip });
canvas.draw_text(&shaped, origin, anchor, color);
canvas.draw_text_clipped(&shaped, origin, anchor, color, clip);
```

A module that sets `z` fails to compile until it removes it. That is the intended signal: the
module's author has to look at the order of its calls, because that order is now all there is.

**The checked-in modules** already submit back to front wherever two things overlap:

- `surge-mod-2048`: the board, the score, the pieces, the button.
- `surge-mod-default`: in each test pair, the sprite behind and then the sprite in front.
- `surge-mod-text`: the frames and the face, then the text.
- `surge-mod-stress`: one layer of tiles that do not overlap.

Each loses its `z` values and is expected to draw the same picture.

**The pipelines.** Neither pipeline tests or writes depth. `make_model_matrix` loses its `z`
parameter and places every quad at one fixed depth in the middle of the clip volume. Vulkan still
clips against the near and far planes when there is no depth test, and a fixed value in the middle
keeps every quad clear of both.

**The render pass.** The depth attachment, the depth image, its layout transition and
`DEPTH_FORMAT` are removed. With dynamic rendering, the depth format a pipeline was created with
must equal the format of the render pass's depth attachment, and "none" on one side must be "none"
on the other. The attachment and the format in both pipelines therefore go in the same commit
(Step 6). Switching the test and the write off is independent of that and comes first, as its own
small commit (Step 4).

### 3.7 What it costs

- **Draw calls.** One per span, where there is one per database today. Each span costs six
  commands: bind pipeline, bind descriptor sets, push constants, viewport, scissor, draw. A module
  that submits all its sprites and then all its text records what it records today, plus nothing.
  A module that alternates pays per alternation. Step 7 measures it.
- **CPU.** One `push` per submitted item: a comparison and an addition, or a new `Vec` element.
  The list keeps its allocation from frame to frame.
- **Dev-mode wire.** One byte more per sprite and per run for the enum tag (Step 1). Four bytes
  less per sprite and per run once `z` is gone (Step 5).
- **GPU memory.** The depth image is freed: four bytes per pixel of the swapchain, about 8 MB at
  1920 x 1080.
- **Fill.** No fragment is rejected by depth any more, so every fragment of every submitted quad
  is shaded and blended. For a module that already submits back to front nothing changes: its
  fragments passed the depth test anyway.

## 4. Implementation plan

Each step compiles, passes `cargo test --workspace` and leaves every checked-in module drawing a
correct frame. No automated test needs a GPU or a window: the logic is kept in pure helpers. Steps
2, 3, 4 and 6 change what the GPU is told, so each also has a short manual check with
`--features validation_layers`, set up as in the human checks of
`docs/design/done/clip-rectangles.md`, Step 6. Tests go in files separate from the module code.

### Step 0: Baseline and `DrawOrder` (`surge-core`, no GPU)

Record the baseline for Step 7 before any code changes: the frame time `surge-mod-stress` logs, in
the staged release binary and in dev mode, with the method of `docs/design/done/clip-rectangles.md`
Steps 1 and 6 (50,000 sprites, 800 x 600 windowed, vsync and FPS cap off, release builds, 45 s per
run, the dev-mode warm-up left out). Record the commit and the hardware.

Add `DrawKind`, `DrawSpan` and `DrawOrder` (§3.3) in a new module
`surge-core/src/vulkan/draw_order.rs`, public like the two databases. Nothing uses it yet.

**Verification:** unit tests in `draw_order_tests.rs`: an empty list has no spans; consecutive
pushes of one kind with contiguous ranges give one span whose count is the sum; pushes that
alternate kinds give one span each, in push order; a zero count is ignored and does not split the
span around it; a push of the same kind that is not contiguous starts a new span; `clear` leaves
no spans; over a mixed sequence, the counts of each kind add up to what was pushed.

### Step 1: One ordered list on the wire (`surge-sdk`, `surge-player`)

Add `DrawOp` and replace `CanvasOps::instances` and `CanvasOps::text_runs` with `draws` (§3.5).
`CanvasProxy` pushes onto it, `apply_ops` replays it, and `WIRE_VERSION` goes up by one from its
value when the step lands. Re-export `DrawOp` from `surge-sdk`. The player still draws all sprites
and then all text, so nothing changes on screen.

**Verification:** the `CanvasOps` round-trip test in `wire.rs` carries sprites and runs
interleaved. A new proxy test makes interleaved calls and asserts the kinds of `draws` in order.
The proxy tests that read `ops.instances` and `ops.text_runs` are moved to `draws`. In
`remote_app.rs`, the counting canvas of the tests also records the sequence of calls, and a test
asserts that `apply_ops` replays sprite, text, sprite in that order and applies the loads first.
The headless reload tests pass at the new wire version.

### Step 2: The databases report slots and draw ranges (`surge-core`)

`SpriteDatabase::add_instance` returns `Option<u32>` and `FontDatabase::add_text_run` returns
`Range<u32>` (§3.3). Split each `draw()` into `prepare()`, `draw_span(first, count)` and
`end_frame()` (§3.4). Each `draw()` stays for this step as those three calls in a row over the
whole occupancy, so the player is not touched and the frame is the same.

**Verification:** `cargo test --workspace` and clippy. Manual, with validation layers, windowed:
the four checked-in modules render as before, with no validation message.

### Step 3: Draw in submission order (`surge-player`, `surge-core`)

`Canvas` becomes the owner of both databases and of a `DrawOrder`, implements `SpriteCanvas` as in
§3.4 and gains `new` and `draw`. `SurgeContext` holds one `Option<Canvas>`. `frame()` calls
`canvas.draw()` where it calls the two `draw()` methods today, and the rebuild path builds a new
`Canvas`. Remove the two `draw()` wrappers of Step 2 and `impl SpriteCanvas for SpriteDatabase`.

From this step on, sprites and text are drawn in the order they were submitted. The depth test is
still on, so an item also has to pass it. The checked-in modules submit in an order that agrees
with their `z` values, so they are expected to look the same.

**Verification:** `cargo test --workspace` and clippy. Manual, with validation layers, windowed:
the four modules render as before. In `surge-mod-2048` the score is now drawn between the board
and the pieces; it must look as it did.

### Step 4: Switch the depth test and the depth write off (`surge-core`)

Remove the `set_depth_test_enabled` call from both pipelines. The depth attachment stays bound and
both pipelines keep its format, so the render pass and the pipelines still agree (§3.6). `z` no
longer decides anything, except that a quad with `z` outside `0..=1` is still clipped.

This is the step where the rule of §3.1 takes effect. It is two lines, on purpose, so that it can
be told apart from everything around it.

**Verification:** manual, with validation layers, windowed: the four modules render as before, with
no validation message. Then, as a throwaway check that is not committed, swap two overlapping
submissions in `surge-mod-default` and see the order on screen follow.

### Step 5: Remove `z` (`surge-sdk`, `surge-core`, modules)

Remove `z` from `InstanceInfo` and `TextRun`, and the `z` argument from `draw_text`,
`draw_text_clipped` and `build_text_run`. `make_model_matrix` takes a position and a scale and
uses the fixed depth of §3.6. Bump `WIRE_VERSION` by one.

Update every use:

- `surge-sdk`: the fixtures in `sprite.rs`, `wire.rs`, `proxy.rs` and `dev.rs`, and the tests in
  `tests/shaping.rs` and `tests/text_run_round_trip.rs`.
- `surge-core`: the two `make_model_matrix` calls, and the rustdoc of `make_ortho_projection`.
- `surge-player`: the fixture in `remote_app.rs`.
- `surge-mod-2048`: the three sprite literals, the `Z` constants of the button and the score, and
  `piece_z` and `board_z` with their getters and their test in `board_geometry.rs`.
- `surge-mod-default`: the two literals and the four assignments. The comment "Test depth buffer"
  becomes a test of draw order.
- `surge-mod-stress`: one literal.
- `surge-mod-text`: the three `_Z` constants, two literals and seven text calls. Its frames are
  submitted before its text, so text that crossed its clip rectangle would show on top of the
  frame, which is what the clip demonstration wants.

State the rule of §3.1 in the rustdoc of `SpriteCanvas`, on the trait and on `add_instance` and
`add_text_run`.

**Verification:** in `render_common_tests.rs`, the two tests of the `z` range
(`full_z_range_lands_inside_vulkan_depth_bounds`, `smaller_world_z_draws_in_front`) are replaced by
one: a quad from `make_model_matrix`, taken through the view and the projection, lands strictly
between 0 and 1 in depth. The round-trip tests pass without the field. `cargo test --workspace`
and clippy. The four modules render as before; this is checked in Step 6, on the same run.

### Step 6: Remove the depth buffer (`surge-core`)

In one commit, because the two sides must agree (§3.6):

- The render pass: no depth attachment in `cmd_render_begin`, no `cmd_transition_depth_image`.
- The pipelines: no `set_depth_format` call in either database.
- The context: no `depth_image` field, no `create_depth_image`, no `destroy_depth_image`, and none
  of their calls in `ctx_new_drop.rs` and `ctx_swpc.rs`.
- What is left without a user: `DEPTH_FORMAT`, `VulkanError::DepthImageCreationError`,
  `GraphicsPipelineBuilder::set_depth_format` and `set_depth_test_enabled`, and `AllocatedImage`
  if the depth image was its only user.

**Verification:** `cargo test --workspace` and clippy, which reports anything left unused. Manual,
with validation layers: the four modules render as before, windowed and with `windowed = false`,
from start-up to closing the window, with no validation message. The fullscreen run rebuilds the
swapchain, which is the other place the depth image was created. A mismatch between the render
pass and a pipeline shows as a validation error on the first draw.

### Step 7: Demonstration, measurement, docs

**Demonstration**, in `surge-mod-text` (§3.0, row 5). Each part shows something that cannot be
drawn today:

- **A panel over text.** A line of text, a translucent panel over part of it, and a label on the
  panel, submitted in that order. The covered part of the line shows through the panel, dimmed.
  The label is not dimmed.
- **Transparent texels.** A sprite with transparent corners over a block of text. The text shows
  in the corners and right up to the sprite's edge, with no rectangular hole and no fringe.
- **The order decides.** Two overlapping translucent squares of different tints, and next to them
  the same two submitted the other way round. The overlaps differ in colour.
- **A fade.** A quad over the three parts above whose alpha goes from 0 to 1 and back. Text and
  sprites fade together, and at alpha 1 nothing shows through. A key freezes it.

**Measurement**, recorded in this step's Resolution with the commit and the hardware:

- `surge-mod-stress` as in Step 0, staged and in dev mode, next to the baseline. This is the cost
  for a module with one span. It is taken before the second mode below is added, so that the two
  runs differ only in the engine.
- The cost of spans: the frame time at a fixed number of sprites as the number of spans grows,
  for example 2, 200, 2,000 and 20,000. `surge-mod-stress` gains a second mode, switched by a key,
  that follows every k-th sprite with a one-glyph text run (§3.0, row 6). The module gains a font
  in its assets and a `max_glyphs` in its config. The first mode stays the default and submits no
  text.

**Docs.** The README describes the rule of §3.1 where it describes the module API, and its lines
for `surge-mod-text` and `surge-mod-stress` are updated.

**Verification:** by a human at the window, with validation layers, windowed and with
`windowed = false`: the four observations above, no validation message, and the other three
modules as before. `cargo test --workspace` green.

## 5. Self-critique

- **No test sees the frame.** Every automated test here checks a list of spans, a wire encoding or
  a matrix. That the GPU draws the spans in order, and that removing the depth attachment left the
  render pass and the pipelines in agreement, is checked by eye and by the validation layers. The
  engine has no frame capture.
- **The engine stops sorting, and offers nothing in return.** A module that built its scene in any
  order and let `z` sort the opaque parts now has to sort. For the checked-in modules that is no
  work. For a module with a real scene it is a list, a key and a sort that every such module will
  write for itself. A helper in `surge-sdk` that collects items with a key and submits them sorted
  is the natural next thing, and it is not in this plan.
- **Draw calls now depend on how the module is written.** A list of a thousand rows, each
  submitted as icon and then label, is two thousand spans and twelve thousand commands. Submitting
  all icons and then all labels is two spans, and is only possible when the rows do not overlap.
  The module API gives no hint of the difference. Step 7 measures where it starts to matter.
- **The cure for that is known and is left out.** One pipeline that draws sprites and glyphs from
  one instance buffer, with the glyph atlas as one more texture, draws any order in one call. It
  merges the two databases, which is a larger change than this plan, and nothing measured yet says
  it is needed.
- **Each span rebinds state that did not change.** The viewport and the scissor are the same for
  every span, and both pipelines read the same view and projection from two separate buffers.
  §3.4 chooses the simple form. If Step 7 shows the span cost matters, this is the first thing to
  trim.
- **`prepare` has an order that only a comment protects.** The texture flush must run before the
  glyph flush because they share one command buffer (§3.4). The hazard is there today, hidden in
  the order of two `draw()` calls. This plan moves it and does not remove it.
- **The two lines that connect the databases to the order list have no test.** `Canvas` needs a
  device, so its `add_instance` and `add_text_run` are covered only by the manual checks. A
  mistake there, such as a span pushed for the wrong kind, shows as text and sprites trading
  places, which is hard to miss on screen and invisible to CI.
- **Overdraw is no longer bounded by anything.** A full-screen background under a full-screen
  opaque panel is shaded twice. For the sprite counts the budgets allow this is not expected to
  show, and it is not measured: `surge-mod-stress` draws one layer.
- **The depth buffer is not coming back cheaply.** Removing the attachment, the image and the
  builder methods is right while nothing uses them. A later feature that wants occlusion per pixel
  has to put all of it back.
- **It breaks every `InstanceInfo` literal and every `draw_text` call again.** The clip plan broke
  the literals by adding a field, and this one breaks them by removing one. A builder or a
  `Default` would have made the first break the last. It is still a separate decision.
- **The wire version changes twice.** Once for the list (Step 1) and once for `z` (Step 5). Doing
  both in one step would save a bump and make that step change the encoding and the meaning of a
  frame at once.
- **Step 3 is a state nobody would ship.** Interleaved draws with the depth test still on is the
  old rule and the new rule together. It exists so that the move to spans and the change of rule
  can be told apart when something looks wrong.
- **The record still carries a 4 x 4 matrix.** With `z` gone it holds a position and a scale, 16
  bytes of information in 64. The plan leaves it, because shrinking it touches both shaders and
  both layout tests for a saving nobody has asked for.

## 6. Open decisions

None. The five that were open are rows 5 to 9 of §3.0.
