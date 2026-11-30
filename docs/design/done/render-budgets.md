# Configurable render budgets

**Status:** Draft. The two structural decisions in §3.0 were settled with the author. The items in
§6 are proposed defaults that are deliberately left open for review before Step 0 starts. No code
has been written.

---

## 1. What is being implemented

The four fixed capacities of the renderer become values read from `config.toml`:

| Budget | Meaning | Today | Where it is fixed today |
|--------|---------|-------|-------------------------|
| `max_sprites` | Sprite instances per frame | 32 | `surge-player/src/lib.rs:82` and `:145` |
| `max_textures` | Textures uploaded in total | 32 | `surge-player/src/lib.rs:83` and `:146` |
| `max_glyphs` | Glyph quads per frame | 4096 | `MAX_GLYPH_INSTANCES`, `font_database/mod.rs:31` |
| `max_fonts` | Fonts loaded in total | 16 | `MAX_FONTS`, `font_database/mod.rs:35` |

They move into a new, optional `[budgets]` section of `EngineConfig`. The player builds both
databases from it, checks the requested values against what the device can actually provide, and
reports an exhausted budget once per frame instead of once per dropped item.

Out of scope, on purpose:

- **The glyph atlas size** (`ATLAS_SIZE`, one fixed 1024 x 1024 page). Making it a number in a file
  would hide the real gap, which is that the atlas can neither grow nor evict. That needs its own
  design.
- **Releasing textures or fonts.** A budget stays a count of everything ever uploaded since the
  database was built.
- **Growing a buffer at runtime.** A budget stays a fixed allocation made when the database is
  built.

## 2. What problem it solves

A module cannot draw more than 32 sprites in a frame or upload more than 32 textures, and nothing
short of editing the player changes that. The numbers were picked when the only modules were small
demos. A tile map, a particle burst or a screen of UI widgets passes 32 sprites at once, and the
33rd is dropped with a warning.

The limits are also inconsistent. Two of them are fields of `CreateInfo` written as literals at two
call sites that must be kept equal by hand; the other two are private constants of
`font_database`. A module can read the first pair through `get_create_info()` and cannot see the
second pair at all.

Two smaller defects sit next to the main one and are fixed in the same plan, because raising the
budgets makes both worse:

- **The texture budget is never checked against the device.** `max_textures` sizes a descriptor
  array (`sprite_database/mod.rs:267`). The engine never reads the device's descriptor limits, and
  the Vulkan specification only guarantees 16 sampled images per shader stage
  (`maxPerStageDescriptorSampledImages`). Today's 32 is already past that guarantee and works only
  because common drivers report far more. A larger number in a config file must fail with a clear
  message on a device that cannot provide it, not with a validation error or a lost device.
- **An exhausted budget floods the log.** `add_instance` logs one warning per dropped sprite, every
  frame (`sprite_database/mod.rs:459`). At 32 that is a nuisance. At thousands of sprites it stalls
  the frame on logging.

## 3. Design overview

### 3.0 The settled decisions

| # | Decision | Choice | Rationale |
|---|----------|--------|-----------|
| 1 | Where the budgets come from | **`config.toml`** | It is the path the design resolution already takes. Both entry points parse it (`surge-player/src/main.rs:17` in dev, each module's `release.rs` in release), so nothing new crosses the dev-mode wire and `SurgeApp` does not change. A module-declared budget would need the player to wait for the module before building its databases. A buffer that grows on demand would need a device drain in the middle of a frame and would stop capping a runaway module. |
| 2 | Which budgets | **Sprites, textures, glyphs per frame, fonts** | These four are plain capacities with the same shape. The atlas size is excluded (§1). |

### 3.1 The data path

```
config.toml                      [budgets]  (optional section, optional keys)
    │  parse_config + validate   surge-sdk/src/config.rs
    ▼
EngineConfig.budgets             BudgetsConfig { max_sprites, max_textures, max_glyphs, max_fonts }
    │  one pure helper           surge-player: create_info(&EngineConfig) -> CreateInfo
    ▼
CreateInfo                       gains max_glyphs and max_fonts
    ├──► SpriteDatabase::new     sizes instance SSBOs and the texture descriptor array;
    │                            checks max_textures against the device limits
    ├──► FontDatabase::new       sizes instance SSBOs; caps the font list
    └──► module                  get_create_info(): pushed with OnLoad / OnSwapchainRecreate
                                 in dev mode, read directly in release
```

### 3.2 Config

```toml
[budgets]
max_sprites  = 4096
max_textures = 32
max_glyphs   = 4096
max_fonts    = 16
```

Every other section of `EngineConfig` is mandatory. This one is not: the section and each key in it
fall back to a default (`#[serde(default)]` on the field, a `Default` impl on `BudgetsConfig`).
Every `config.toml` that exists today keeps parsing, including the per-developer working copy at
the repository root that is not tracked and therefore cannot be migrated by a commit.

`EngineConfig::validate` rejects a zero in any of the four. A zero-sized buffer and a zero-length
descriptor array are both invalid to create, so this is the same "would panic or fail later" class
the function already covers for the resolution.

The defaults are an open decision (§6.1).

### 3.3 `CreateInfo` carries all four

`CreateInfo` gains `max_glyphs: u32` and `max_fonts: u32`. `FontDatabase::new` already receives the
same `CreateInfo` as `SpriteDatabase::new` and today reads only the design resolution from it; it
now reads its two budgets from it too, and the two constants are deleted.

The reason to put them in `CreateInfo` rather than in a private argument of `FontDatabase::new` is
the module. In dev mode the player reads the `config.toml` of its working directory, which is a
developer's working copy and can drift from the one checked in next to the module. A module that
needs a certain capacity can compare `get_create_info()` against it at load and fail loudly. That
only works if all four are visible.

`CreateInfo` is serialized into `Request::OnLoad` and `Request::OnSwapchainRecreate`, so this is a
wire change: `WIRE_VERSION` is bumped by one from its value at the time the step lands.

The two duplicated `CreateInfo` literals in the player (`init_graphics` and the swapchain-recreate
branch of `frame`) are replaced by one pure function of `EngineConfig`, which is unit-testable
without a window.

### 3.4 Checking the texture budget against the device

`SpriteDatabase::new` queries `VkPhysicalDeviceLimits` and compares `max_textures` against the
smaller of `maxPerStageDescriptorSampledImages` and `maxDescriptorSetSampledImages`. Those are the
limits that apply, because the material set is not `UPDATE_AFTER_BIND` (`sprite_database/mod.rs:669`).
If the request is larger, construction fails with a new `VulkanError` variant that names both
numbers, and the player exits through its existing fatal-error path.

The comparison is a pure function `(requested, limits) -> Result`, so it is tested without a GPU.

Failing is preferred over clamping. A clamped budget would let the player start and then fail at
the first upload past the clamp, far from the cause. The alternative is recorded in §6.3.

The other three budgets have no comparable device limit. The instance buffers are addressed by
buffer reference, not through a descriptor, so `maxStorageBufferRange` does not apply, and their
size is bounded by memory alone (§3.5). `max_fonts` is a length check on a `Vec`.

### 3.5 What a budget costs

| Budget | Cost per unit | At the proposed default |
|--------|---------------|-------------------------|
| `max_sprites` | 112 bytes x `FRAMES_IN_FLIGHT` (2) of host-visible memory | 4096 -> about 0.9 MiB |
| `max_glyphs` | 96 bytes x `FRAMES_IN_FLIGHT` (2) | 4096 -> about 0.75 MiB (unchanged) |
| `max_textures` | One descriptor slot; no memory until a texture is uploaded | - |
| `max_fonts` | Nothing until a font is loaded | - |

The dev-mode wire is not a constraint at these sizes. One frame is one message of at most 64 MiB
(`MAX_FRAME_LEN`, `wire.rs:18`) and a sprite is on the order of 50 bytes encoded, so the frame
limit is reached above a million sprites. Whether dev mode is *fast enough* at tens of thousands of
sprites is a separate question that this plan does not answer (§5).

### 3.6 Reporting an exhausted budget

Each database counts what it dropped during a frame and logs one warning in `draw()`, with the
count and the budget's config key, then resets the count. `add_instance` and `add_text_run` stop
logging per item. The rule "N dropped -> one line naming N and the key" is a pure function that
returns the message, so it is tested without a GPU.

`upload_texture` and `load_font` keep returning an error when their budget is full. Those are
load-time calls, they happen once, and the caller has to know.

## 4. Implementation plan

Each step compiles and is testable on its own. No step needs a GPU or a window. Tests go in files
separate from the module code.

### Step 0: `[budgets]` in `EngineConfig` (`surge-sdk`) ✅

Add `BudgetsConfig` with the four fields and a `Default` impl, and an `EngineConfig::budgets` field
with `#[serde(default)]`. Extend `validate` to reject a zero in any of them. Nothing reads the new
field yet, and the defaults in this step are today's values (32, 32, 4096, 16), so behaviour does
not change.

**Verification:** config tests for a file with no `[budgets]` section, a section with one key, a
section with all four, and a zero in each key. The existing config tests live inline in
`config.rs`; the new ones go in a separate test file, and the step says so in its Resolution if the
existing ones are moved along with them.

**Resolution:** Added `BudgetsConfig` (four `u32` fields, `Default` = 32 / 32 / 4096 / 16) and
`EngineConfig::budgets` with `#[serde(default)]`. `validate` rejects a zero in any budget and names
the key (`budgets.<key> must be greater than 0`). Decisions taken with the author before starting:
the section is `[budgets]` (§6.6), there is no upper ceiling (§6.5), and — beyond the plan —
`BudgetsConfig` is `#[serde(deny_unknown_fields)]`, because with every key optional a misspelled
key would otherwise be ignored silently and the default used. The rest of `EngineConfig` stays
lenient. The four existing inline config tests were moved, unchanged, to
`surge-sdk/src/config_tests.rs` (included via `#[path]`, so `validate` stays private), next to the
new tests: no section, an empty section, one key, all four keys, a zero in each key, an unknown key,
and a negative value. `cargo test -p surge-sdk config`: 11 passed. `cargo clippy --workspace
--all-targets`: no new warnings. `cargo test --workspace`: everything passes except the two
`surge-player` reload tests in `remote_app.rs`, which fail before reaching any config code because
they expect the test binary under `<target>/<profile>/deps`, while the local Cargo places it under
`target/debug/build/<crate>/<hash>/out`. That failure is independent of this step.

### Step 1: The player builds `CreateInfo` from the config (`surge-player`) ✅

Add one pure function that builds `CreateInfo` from `&EngineConfig` and call it from
`init_graphics` and from the swapchain-recreate branch of `frame`, replacing both literals.
`max_sprites` and `max_textures` now come from the config.

**Verification:** a unit test that the function copies the two budgets and the design resolution
from a config. `cargo test --workspace` green. Manual: with `max_sprites = 1` in the root
`config.toml`, a module that draws more than one sprite shows exactly one.

**Resolution:** Added the private function `create_info(&EngineConfig) -> CreateInfo` in
`surge-player/src/lib.rs`, which copies `budgets.max_sprites`, `budgets.max_textures` and the design
resolution. It keeps the blending and filtering modes as they were. `init_graphics` and the
swapchain-recreate branch of `frame` both call it, and both literals are gone. The unit test is in
`surge-player/src/lib_tests.rs` (pulled in with `#[path]`). It builds a config with non-default
budgets (1234 / 7) so that a hard-coded 32 would fail it. `cargo test -p surge-player create_info`:
1 passed. `cargo clippy --workspace --all-targets`: no warnings in `surge-player`. `cargo test
--workspace`: everything passes except the same two `remote_app.rs` reload tests noted in Step 0,
which fail in `RemoteApp::new` before any `CreateInfo` code runs. Manual check, done by the author
with `surge-mod-default` and `max_sprites = 1` in the root `config.toml`: one sprite is drawn, and
the dropped sprites produce the per-item warnings that Step 4 will replace.

### Step 2: Glyph and font budgets through `CreateInfo` (`surge-sdk`, `surge-core`, `surge-player`) ✅

Add `max_glyphs` and `max_fonts` to `CreateInfo` and bump `WIRE_VERSION`. `FontDatabase` reads both
from its `CreateInfo`; delete `MAX_GLYPH_INSTANCES` and `MAX_FONTS`. `ATLAS_SIZE` and
`ATLAS_GUTTER` stay. Update every `CreateInfo` literal: the player's helper from Step 1 and the
test fixtures in `proxy.rs`, `wire.rs`, `dev.rs` (two), `surge-sdk/tests/shaping.rs`,
`remote_app.rs` and `surge-mod-2048/src/score_display_tests.rs`.

**Verification:** the existing `CanvasOps` and request round-trip tests in `wire.rs` cover the two
new fields once their fixture sets them to distinct values. The headless reload test in
`surge-player` still passes, which proves a module built at the new wire version handshakes.

**Resolution:** `CreateInfo` gained `max_glyphs` and `max_fonts`, placed after `max_textures`.
`WIRE_VERSION` went from 3 to 4. `FontDatabase` sizes its instance SSBOs from `ci.max_glyphs`, caps
`add_text_run` with it, and caps `load_font` with `ci.max_fonts`. The two constants are deleted.
Both caps now compare with `>=` rather than `==`. With a value read from the config that is purely
defensive, because the counters can't pass the cap. The player's `create_info` copies both new
budgets, and its unit test now sets all four to non-default values (1234 / 7 / 567 / 3). The `wire.rs`
fixture now sets four distinct values (32 / 31 / 4095 / 15). The other fixtures (`proxy.rs`,
`dev.rs`, `remote_app.rs`, `shaping.rs`, `score_display_tests.rs`) got today's defaults, 4096 and
16. `dev.rs` has only one literal to change, because its second `CreateInfo` uses `..create_info()`.
`cargo test --workspace` passes except for the same two `remote_app.rs` tests noted in Step 0: they
can't find the module binary under this Cargo's build-dir layout. To still run this step's check, the
`surge-player` test binary was copied, untracked, into `target/debug/deps/` and run from there:
`reload_recovers_from_a_crashed_module` and `text_run_survives_proxy_wire_apply_ops` both pass
against a freshly built `surge-mod-default`, so the version-4 handshake succeeds. `cargo clippy
--workspace --all-targets`: no warnings in the changed files. `docs/design/text-rendering.md` still
names the deleted constants. It was left alone because it records that plan as it was carried out.

### Step 3: Check `max_textures` against the device (`surge-core`) ✅

Add the pure limit check of §3.4 and the new `VulkanError` variant, query the limits in
`SpriteDatabase::new`, and fail construction when the request does not fit. Log the two device
limits at `info` level once, so a bug report shows them.

**Verification:** unit tests of the pure check at, below and above a limit, and with the two limits
in either order. Manual: `max_textures` set above the logged limit makes the player exit with the
new message and no validation-layer error (run with `--features validation_layers`).

**Resolution:** The pure check lives in `surge-core/src/vulkan/sprite_database/texture_limits.rs`,
with its tests in `texture_limits_tests.rs` (pulled in with `#[path]`). `check_texture_budget` fails
with the new `VulkanError::TextureBudgetExceedsDevice { requested, limit, limit_name }`, whose
message names the config key, both numbers and the limit that binds. `SpriteDatabase::new` runs it
first, before it allocates anything, so a rejected budget leaks nothing. There are three deviations,
all agreed with the author. First, the check also covers `maxPerStageResources`, less the one color
attachment, because it caps the fragment stage's textures as well: the spec guarantees only 128,
and samplers don't count against it. Second, the limits are queried and logged at `info` once, in
`VulkanContext::new`, and kept on the context as `device_limits`, rather than queried in
`SpriteDatabase::new`. The sprite database is rebuilt on every swapchain recreate, so logging there
would not have been "once". Third, `init_graphics` in `surge-player` now destroys the swapchain when
a database fails to build. Before, the context was dropped there with a live swapchain, because
`exiting` only tears down a stored context. That would have broken this step's "no validation-layer
error" check. Tests cover a request below, at and above the limit, the two sampled-image limits in
either order, the color-attachment allowance, and a zero `maxPerStageResources` without underflow.
`cargo test -p surge-core texture_limits`: 6 passed. `cargo test --workspace --no-fail-fast`:
everything passes except the same two `remote_app.rs` tests noted in Step 0. `cargo clippy
--all-targets` on `surge-core` and `surge-player`: no warnings in the changed code. Manual check,
done by the author with `surge-mod-default`: the device logs 200 for both
`maxPerStageDescriptorSampledImages` and `maxPerStageResources`. With `max_textures = 250` the
player exits with "budgets.max_textures is 250, but this device supports at most 199
(maxPerStageResources minus the color attachment)", and with validation layers on it reports no
validation error. On this device the third limit is the one that binds: with only the two limits
of §3.4, `max_textures = 200` would have passed the check and still been over the fragment stage's
resource limit.

### Step 4: One warning per frame for an exhausted budget (`surge-core`) ✅

Replace the per-item warnings in `SpriteDatabase::add_instance` and `FontDatabase::add_text_run`
with a per-frame dropped count that `draw()` reports and resets (§3.6). The out-of-range
`texture_id` and `font_id` warnings are a different fault and are left as they are.

**Verification:** unit tests of the message function for zero (no message), one and many dropped
items. Manual: a module that overruns `max_sprites` produces one line per frame.

**Resolution:** The pure function `budget_overflow_message(dropped, items, key, budget)` lives in
`render_common.rs`, which both databases already share, and returns `None` for zero dropped. Each
database has a `dropped` counter. `add_instance` and `add_text_run` increment it instead of
logging, and `draw()` logs the message once at `warn` and resets the counter along with
`occupancy`. Both counters saturate. Two decisions were taken with the author. First, the glyph
count includes every glyph that was never processed: the rest of the run that overflowed plus every
glyph of later runs. That over-counts glyphs that draw nothing, such as spaces, but it never has to
rasterize just to count. Second, `add_instance` now checks `texture_id` before the budget, so a
sprite with a bad id is still warned about once the budget is full and is not counted as a budget
drop. The out-of-range `texture_id` / `font_id` warnings and the subtexture warning are unchanged.
The message's tests are in `render_common_tests.rs`: zero, one and many dropped. Only the message
is tested. The counting inside the databases needs a GPU and is not. `cargo test -p surge-core`:
all pass, including the 2 new tests. `cargo test --workspace --no-fail-fast`: everything passes
except the same two `remote_app.rs` tests noted in Step 0. `cargo clippy --all-targets` on
`surge-core` and `surge-player`: no warnings in the changed code. Manual check, done by the author
with `surge-mod-default` and `max_sprites = 1` in the root `config.toml`: one line per frame,
"dropped 5 sprites this frame: budgets.max_sprites (1) is full".

### Step 5: Raise the defaults; document (`surge-sdk`, docs) ✅

Change the `Default` impl of `BudgetsConfig` to the values agreed in §6.1. Document `[budgets]` in
`AGENTS.md` next to the CWD contract, including that the root working copy is the one the dev
player reads. Add the section to a checked-in module `config.toml` only where that module needs
more than the default.

**Verification:** `cargo test --workspace` green. Manual, on the machine at hand: run each
checked-in module from the repository root with validation layers on and confirm no new warning.
Then the measurement described in §6.4, with its numbers recorded in this step's Resolution.

**Resolution:** The author settled §6.1 as proposed: `BudgetsConfig::default()` is now
4096 / 32 / 4096 / 16, so only the sprite default changes. The author settled §6.4 against the
proposal and chose a committed stress module, `surge-mod-stress`. Every frame it draws exactly
`get_create_info().max_sprites` sprites in a grid that fills the screen, and every two seconds it
logs fps, mean and worst frame time. The first window is discarded because it includes startup.
Its checked-in `config.toml` sets `max_sprites = 50000` and turns vsync and the FPS cap off. It is
the only checked-in config with a `[budgets]` section. The frame-time and grid helpers are tested
in `frame_stats_tests.rs` and `grid_tests.rs` (7 tests). `AGENTS.md` gained a "Render budgets"
section under the CWD contract, and its list of crates with tests now names `surge-mod-stress`.

There is one deviation, agreed with the author. The first measurement exposed a player bug that
predates this plan: `frame()` reset `last_update_call_timer` after `update` returned, so `dt` left
out the time spent inside `update`. The reported frame times were too low (0.08 ms per frame in dev
mode at 50,000 sprites, faster than release), and any module with an expensive `update` animated
too slowly. Moving the mouse sped things up, because event handling falls outside `update`. `dt`
is now measured from the start of one `update` to the start of the next. The frame loop needs a
window, so this fix has no automated test.

`cargo test --workspace --no-fail-fast`: everything passes except the same two `remote_app.rs`
tests noted in Step 0. `cargo clippy`: no new warnings in the changed crates. Manual check, done by
the author: every checked-in module runs in debug, release and staged release with no new warning.
That check was made before the `dt` fix.

Measurement at 50,000 sprites, 800 x 600, vsync off, with the `dt` fix. Each figure is one 2 s
window, done by the author. The hardware was not recorded.

| Build | fps | Mean | Worst |
|-------|-----|------|-------|
| Staged release binary | 724.6 | 1.38 ms | 5.00 ms |
| Dev mode, release player and module | 160.7 | 6.22 ms | 31.79 ms |
| Dev mode, debug player and module | 8.2 | 121.26 ms | 122.98 ms |

At this count a release build in either mode stays within a 60 Hz frame. Dev mode costs about 4.5x
the staged binary, which fits the whole sprite list crossing the socket every frame. A debug build
is unusable at this count, so debug-mode stress runs should use a few thousand sprites. Only one
window per build was recorded, so these figures show orders of magnitude, not a benchmark.

## 5. Self-critique

- **This raises a ceiling; it does not show that the engine performs under it.** After Step 5 a
  module may ask for 50,000 sprites. Nothing in this plan has drawn that many. The instance buffer
  is rewritten in full every frame, each `add_instance` builds a 4 x 4 matrix on the CPU, and in dev
  mode every sprite is serialized, sent over loopback and deserialized. The plan is honest only if
  Step 5 measures at least one large count and writes the result down (§6.4).
- **A fixed budget is still a guess the module author has to make.** The alternative, buffers that
  grow, was rejected for its mid-frame device drain. The cost of that choice is that a module
  either over-reserves or drops sprites, and finds out which at runtime. The per-frame warning of
  Step 4 is the only feedback.
- **The dev-mode config can still drift from the module's.** Putting all four budgets in
  `CreateInfo` lets a module detect the drift. It does not prevent it, and no module is made to
  check.
- **The device check covers one of four budgets.** The other three are bounded by memory, and a
  very large value fails as an allocation error from `Buffer::new`, with a generic message. That is
  accepted: the message is not good, but the failure is at startup and names an allocation.
- **`max_textures` remains a weak budget.** It counts images, not bytes. Thirty-two 4096 x 4096
  textures are 2 GiB of video memory and pass every check here. A real texture budget is a memory
  budget, and it belongs with texture release, which this plan excludes.
- **The descriptor limit that is guaranteed is 16.** Any default above that relies on the driver
  being generous. Step 3 turns that reliance from undefined behaviour into a clear startup error,
  which is the most this plan can do without changing how textures are bound.
- **Two more fields in `CreateInfo` are two more fields in every test fixture.** The struct has no
  `Default` and is built by literal in eight places, seven of them test fixtures. That is churn now
  and again at the next field.

## 6. Open decisions

Proposed defaults that the author has not confirmed.

1. **Default values.** Proposed: `max_sprites = 4096`, `max_textures = 32`, `max_glyphs = 4096`,
   `max_fonts = 16`. Only the sprite default changes, at a cost of under 1 MiB. The texture default
   stays because it is the one with a device limit behind it. Alternative: keep 32 sprites as the
   default so that Step 5 changes no behaviour and every module opts in.
2. **Expose glyph and font budgets to the module.** Proposed: yes, through `CreateInfo`, at the cost
   of a wire bump (§3.3). Alternative: a private argument of `FontDatabase::new`, no wire change,
   and the module cannot see them.
3. **Texture budget above the device limit.** Proposed: fail at startup (§3.4). Alternative: clamp,
   warn, and report the clamped value through `get_create_info()`.
4. **How the large-count measurement is made.** Proposed: a temporary local edit of an existing
   module that draws `max_sprites` sprites, measured once in dev and once in release, numbers
   recorded in Step 5, edit not committed. Alternative: a small committed stress module, which
   keeps the measurement repeatable at the cost of one more module to maintain.
5. **An upper bound in `validate`.** Proposed: none; memory and the device decide. Alternative:
   reject values above a fixed sanity ceiling so a typo such as an extra zero fails in the config
   parser rather than as an allocation error.
6. **Name of the section.** Proposed: `[budgets]`. Alternative: four keys under the existing
   `[renderer]` section.
