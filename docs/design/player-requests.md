# Player requests: quit, fullscreen, vsync and the cursor

**Status:** Draft. Rows 1 to 6 of §3.0 were confirmed by the author on 2026-12-21. The items of §6
are proposed defaults, left open for review before Step 0 starts. No code has been written.

---

## 1. What is being implemented

A module can ask the player for six things, and can read back the state of the window:

| Request | Effect |
|---------|--------|
| `Quit` | The player closes, by the same path as the window's close button. |
| `SetFullscreen(bool)` | Borderless fullscreen on the monitor the window is on, or back to a window. |
| `SetVsync(bool)` | The swapchain is rebuilt with the matching present mode. |
| `SetCursorIcon(CursorIcon)` | The shape of the system cursor over the window. |
| `SetCursorVisible(bool)` | The system cursor is shown or hidden over the window. |
| `SetCursorConfined(bool)` | The cursor is kept inside the window, or released. |

- A new `surge-sdk` type, `PlayerControl`, carries the requests one way and the window state the
  other. It is a plain struct, not a trait.
- `on_load`, `on_swapchain_recreate` and `update` receive it as a new last parameter.
- The dev-mode wire carries the window state to the module and the requests back.
- The player applies the requests after the callback returns, in release and in dev mode alike.

Out of scope, on purpose:

- **Events from the player to the module**: focus gained or lost, cursor left the window, modifier
  state, and a close request the module could refuse. This plan is one direction only.
- **The handle in the input callbacks.** Their signatures stay (§3.0, row 3).
- **Exclusive fullscreen, video modes and the choice of monitor.**
- **The window's size, title and icon, and a resizable window.**
- **Cursor lock** (relative motion with the cursor held in place), custom cursor images and
  setting the cursor's position.
- **The FPS cap.** `cap_fps` and `fps_cap` stay values of `config.toml`.
- **Persistence.** The engine saves nothing. `config.toml` stays the start state (§3.7).

## 2. What problem it solves

The module contract has one direction. The player calls the module, and the module answers with
draw calls. The wire says so in a comment: "the module has no way to ask the player anything
mid-turn" (`surge-sdk/src/wire.rs:23`). Four things follow.

1. **A module cannot end the program.** The only exit is `WindowEvent::CloseRequested`
   (`surge-player/src/lib.rs:393`). A "Quit" entry in a menu has nothing to call. With
   `windowed = false` the window is borderless and has no close button, so the user is left with
   the window manager's shortcut.
2. **Fullscreen and vsync are fixed at start-up.** Both are read once from `config.toml`
   (`lib.rs:328`, `surge-core/src/vulkan/ctx_swpc.rs:142`). Changing either means editing a file
   and starting again. A display-options screen cannot be built.
3. **The cursor is always the system arrow, always visible, always free.** A module cannot show a
   hand over a button or a text beam over a text field. A module that draws its own cursor sprite
   gets two cursors. A module that scrolls when the cursor touches the window's edge loses the
   cursor to the desktop instead.
4. **A module cannot see the window's state either.** `get_create_info()` gives the design
   resolution and the budgets. Whether the window is fullscreen, and whether vsync is on, is in
   the player's copy of the config and nowhere else.

Any module with a menu meets the first two. Any module with a pointer-driven interface meets the
third.

## 3. Design overview

### 3.0 The settled decisions

| # | Decision | Choice | Rationale |
|---|----------|--------|-----------|
| 1 | How a module reaches the player | **A separate handle, passed as an extra callback parameter** | Drawing and window control stay apart: `SpriteCanvas` keeps to what is drawn. Rejected: a `request` method on `SpriteCanvas`, which changes no callback signature but puts window control on the drawing trait and adds a method to every implementor, test canvases included. Rejected: a `take_requests` hook on `SurgeApp` that the player polls, which leaves every module to keep and drain its own queue. |
| 2 | What the handle is | **A plain struct, `PlayerControl`** | It holds the window state and a queue of requests. The caller fills in the state before a callback and drains the queue after it. There is one implementation for both modes, and a module's tests build one directly. Rejected: a trait object like the canvas. Release mode could then apply a request at once, but dev mode cannot, so the two modes would differ or the freedom would go unused. Module tests would need a mock. |
| 3 | Which callbacks receive it | **The three that receive a canvas** | `on_load`, `on_swapchain_recreate` and `update`. Rejected: the four input callbacks as well. Seven signatures would change in every module, and a request made in an input callback would still take effect only after the next `update`. A module that quits on a key press records the key and asks in `update`. |
| 4 | Whether the module can read the state back | **Yes, from the handle: `player.window_state()`** | A request can fail or be overridden: the driver may lack the present mode, and the window manager may change fullscreen on its own. A menu has to show what is true. Rejected: requests only, where a module assumes the config values and that every request worked. Rejected: reading it from the canvas, which splits window control over two objects. |
| 5 | How long a cursor request lasts | **Until the next request of the same kind** | As in the windowing library. The player skips a request that changes nothing, so a module may repeat one every frame. Rejected: one frame, like sprites. A module would have to repeat every setting every frame, and a frame that is not run would have no defined cursor. |
| 6 | Where the demonstration lives | **`surge-mod-text`** | It already loads a font, so it can show the keys and the state it reads back. Rejected: `surge-mod-default`, which has no font and is the module the reload test builds. Rejected: a new module, which is one more to maintain and stage. |

### 3.1 The module API (`surge-sdk`)

```rust
pub enum PlayerRequest {
    Quit,
    SetFullscreen(bool),
    SetVsync(bool),
    SetCursorIcon(winit::window::CursorIcon),
    SetCursorVisible(bool),
    SetCursorConfined(bool),
}

pub struct WindowState {
    pub fullscreen: bool,
    pub vsync: bool,
}

pub struct PlayerControl { /* window_state: WindowState, requests: Vec<PlayerRequest> */ }

impl PlayerControl {
    // For the module.
    pub fn request(&mut self, request: PlayerRequest);
    pub fn window_state(&self) -> WindowState;

    // For whoever calls the module: the player, the dev-mode loop, a test.
    pub fn new(window_state: WindowState) -> Self;
    pub fn set_window_state(&mut self, window_state: WindowState);
    pub fn take_requests(&mut self) -> Vec<PlayerRequest>;
}
```

```rust
pub trait SurgeApp {
    fn on_load(&mut self, _: &mut dyn SpriteCanvas, _: &mut PlayerControl) {}
    fn on_swapchain_recreate(&mut self, _: &mut dyn SpriteCanvas, _: &mut PlayerControl) {}
    fn update(&mut self, _: f32, _: &mut dyn SpriteCanvas, _: &mut PlayerControl) {}
    // The input callbacks, on_unload, reload and is_faulted are unchanged.
}
```

A module that quits on Escape and toggles fullscreen on F:

```rust
fn keyboard_event(&mut self, _: DeviceId, event: KeyEvent, _: bool) {
    if event.state == ElementState::Pressed && !event.repeat {
        self.pressed.push(event.physical_key);
    }
}

fn update(&mut self, dt: f32, canvas: &mut dyn SpriteCanvas, player: &mut PlayerControl) {
    for key in self.pressed.drain(..) {
        match key {
            PhysicalKey::Code(KeyCode::Escape) => player.request(PlayerRequest::Quit),
            PhysicalKey::Code(KeyCode::KeyF) => {
                let fullscreen = player.window_state().fullscreen;
                player.request(PlayerRequest::SetFullscreen(!fullscreen));
            }
            _ => {}
        }
    }
    // draw
}
```

`CursorIcon` is the windowing library's own enum. `surge-sdk` already re-exports `winit` and
already puts its types on the wire (`MouseButton`, `KeyEvent`'s fields), and its `serde` feature
covers `CursorIcon`.

### 3.2 The rules

- **A request takes effect after the callback returns.** Never during it. This holds in both
  modes, so a module behaves the same in a dev build and in a release build.
- **The last request of each kind wins.** `SetFullscreen(true)` followed by `SetFullscreen(false)`
  in one callback is one request for a window.
- **A request that changes nothing does nothing.** No swapchain rebuild, no call to the window.
- **`Quit` ends the list.** The player exits and applies nothing else from that callback. The
  frame that asked is still drawn. `on_unload` runs, as it does when the window is closed.
- **The window state is what the player observed before the callback.** A request never shows in
  it during the same callback. Fullscreen shows once the window system has made the change, which
  can take several frames. A menu draws from `window_state()`, not from what it last asked for.
- **A request can fail.** The failure is logged by the player. For fullscreen and vsync the module
  sees it as a state that did not change. For the cursor it sees nothing (§5).
- **A faulted module's requests are dropped**, with the rest of its turn.

### 3.3 The data path

```
RELEASE (one process)
  SurgeContext.control : PlayerControl
    control.set_window_state(observed)
    app.update(dt, &mut canvas, &mut control)        module: player.request(...)
    apply(control.take_requests())

DEV (two processes)
  PLAYER  SurgeContext.control                        the same three lines as above
    RemoteApp::update(dt, canvas, player)
      -> Request::Frame { dt, input_events, window_state: player.window_state() }
  MODULE  drive(): control : PlayerControl
    control.set_window_state(window_state)
    app.update(dt, &mut proxy, &mut control)          module: player.request(...)
      <- Response::Turn { ops: proxy.take_ops(), requests: control.take_requests() }
  PLAYER  RemoteApp
    apply_ops(ops, canvas)
    for request in requests { player.request(request) }   only if the turn did not fault
  PLAYER  SurgeContext
    apply(control.take_requests())
```

`RemoteApp` is a `SurgeApp`, so it receives the player's `PlayerControl` like any other app and
passes the module's requests on to it. The code that applies them is therefore the same in both
modes, and so is the moment: after the callback, before the frame is drawn.

### 3.4 What the player does with a request (`surge-player`)

The decision is separated from the window, so that it can be tested without one. A new module
`requests.rs` holds a pure function:

```rust
pub(crate) struct CursorState { icon: CursorIcon, visible: bool, confined: bool }

pub(crate) struct InEffect { fullscreen: bool, vsync: bool, cursor: CursorState }

pub(crate) struct Changes {
    quit: bool,
    fullscreen: Option<bool>,
    vsync: Option<bool>,
    cursor_icon: Option<CursorIcon>,
    cursor_visible: Option<bool>,
    cursor_confined: Option<bool>,
}

pub(crate) fn plan(in_effect: &InEffect, requests: &[PlayerRequest]) -> Changes;
```

`plan` applies the rules of §3.2: the last request of each kind, and `None` for one that equals
what is in effect. `SurgeContext::apply_requests` then makes one call per `Some`:

| Change | Compared with | What the player does |
|--------|---------------|----------------------|
| `quit` | | `event_loop.exit()`. `exiting()` runs `on_unload` and tears down, as today. |
| `fullscreen` | `window.fullscreen().is_some()` | `window.set_fullscreen(Some(Fullscreen::Borderless(None)))` or `set_fullscreen(None)`. The swapchain follows by the existing path: a `Resized` event, a rebuild at the new extent, new databases, `on_swapchain_recreate`. |
| `vsync` | `engine_config.renderer.vsync` | Stores the value there and requests a rebuild with a new `RebuildReason::PresentModeChanged`. Format and extent are unchanged, so the databases are kept and `on_swapchain_recreate` is not called. |
| `cursor_icon` | `CursorState::icon` | `window.set_cursor(icon)`. |
| `cursor_visible` | `CursorState::visible` | `window.set_cursor_visible(visible)`. |
| `cursor_confined` | `CursorState::confined` | `window.set_cursor_grab(Confined)` or `(None)`. An error is logged as a warning. The wanted value is kept, for §3.6. |

Three notes on the table:

- **Fullscreen is compared with the window, vsync with the wanted value.** If the window manager
  took the window out of fullscreen, a request for fullscreen must act. For vsync it is the other
  way round. Where the driver lacks `IMMEDIATE`, a request for vsync off falls back to `FIFO`
  (`surge-core/src/vulkan/image.rs:87`). Compared with the observed mode, the same request would
  rebuild the swapchain every time it is made.
- **`Borderless(None)` is the monitor the window is on.** Start-up passes the primary monitor
  (`lib.rs:331`), because there is no window yet to ask.
- **The cap is not touched.** `cap_fps` and `fps_cap` apply whenever vsync is off
  (`lib.rs:294`), whoever turned it off.

`apply_requests` is called after each of the three callbacks: after `on_load` in `resumed`, and
after `on_swapchain_recreate` and `update` in `frame`. Both places have the event loop at hand.

### 3.5 Reading the state back (`surge-core`, `surge-player`)

Before each of the three callbacks the player sets:

```rust
WindowState {
    fullscreen: window.fullscreen().is_some(),
    vsync: vulkan_context.vsync_active(),
}
```

`vsync_active` is new. `create_swapchain` stores the present mode it chose in `SwapchainData`, and
`vsync_active` is true unless that mode is `IMMEDIATE`. The choice itself moves into a pure helper,
`choose_present_mode(vsync, available)`, so that the fallback can be tested.

The cursor is not in `WindowState`. The module set it and nothing else changes it, except a fault
or a reload (§3.6), after which a new module instance starts from the default anyway.

### 3.6 Who owns what

- **Fullscreen and vsync belong to the window.** They survive a module reload and a fault. A
  reloaded module finds them in `window_state()` in its `on_load`.
- **The cursor belongs to the module instance.** When the instance is gone, the cursor goes back
  to the default icon, visible and free. That is on the transition into the faulted state
  (`lib.rs:133`) and on a reload (`lib.rs:447`). Without this, a module that hid and confined the
  cursor and then crashed would leave the developer with no pointer.
- **Confinement yields to focus.** On `WindowEvent::Focused(false)` the player releases the grab.
  On `Focused(true)` it applies the wanted confinement again. The module is not told. On X11 a
  pointer grab holds until it is released, so without this the pointer could not follow the user
  to another window.
- **A paused player applies nothing.** `update` is not called while the window is minimized, so
  there is no callback to make a request in.

### 3.7 Start-up values

`config.toml` stays the start state: `[window] windowed` and `[renderer] vsync`. The engine writes
nothing back.

A module that remembers the user's display settings can apply them in two ways:

- **In a release build, before the window exists.** The module's `main` parses the config and
  passes it to `surge_player::run`. It can set `window.windowed` and `renderer.vsync` in between.
  This works today and needs nothing from this plan.
- **By a request in `on_load`.** This is the only way in dev mode, where the player reads the
  config itself. A fullscreen request there costs a second upload of everything `on_load` just
  uploaded (§3.9).

### 3.8 The dev-mode wire (`surge-sdk`)

```rust
pub enum Request {
    OnLoad { create_info: CreateInfo, window_state: WindowState },
    OnSwapchainRecreate { create_info: CreateInfo, window_state: WindowState },
    Frame { dt: f32, input_events: Vec<InputEvent>, window_state: WindowState },
    Shutdown,
}

pub enum Response {
    Handshake { wire_version: u16 },
    Turn { ops: CanvasOps, requests: Vec<PlayerRequest> },   // was CanvasOps(CanvasOps)
    ShutdownAck,
}
```

- `CanvasOps` is unchanged. It stays "everything a module did to its canvas".
- `WIRE_VERSION` goes up by one from its value when the step lands.
- `docs/design/draw-order.md` also changes the wire, inside `CanvasOps`. The two plans do not
  depend on each other and can land in either order. Both touch the tests that match on
  `Response::CanvasOps`, so whichever lands second has those lines to merge.

### 3.9 What it costs

- **Every module.** Three signatures gain a parameter, used or not.
- **Dev-mode wire.** Two bytes more per request to the module, and one byte more per reply with no
  requests.
- **Per frame.** One `window.fullscreen()` call, one read of the stored present mode, and one
  `plan` over a list that is almost always empty.
- **A vsync change.** One swapchain rebuild with the databases kept. That was measured at 3 to
  11 ms (`docs/bugs/done/xwayland-suboptimal-rebuild.md`, the table of rebuild costs).
- **A fullscreen change.** One rebuild with new databases, about 24 ms in the same table for a
  module with almost no assets, plus the module uploading everything again in
  `on_swapchain_recreate`. The player reads and decodes every file again, so this grows with the
  module's art. It is what any change of window size costs today.

## 4. Implementation plan

Each step compiles, passes `cargo test --workspace` and leaves every checked-in module running as
before. No automated test needs a GPU or a window: the decisions are in pure helpers. Tests go in
files separate from the module code. The steps that touch the window have a manual check, made by
a person, with `--features validation_layers`, on a Wayland session and again through XWayland
(`env -u WAYLAND_DISPLAY`, as in the human checks of `docs/design/done/clip-rectangles.md`).

Steps 4 to 7 each add one or more keys to `surge-mod-text`, so that every manual check uses
committed code. Step 8 adds the legend.

### Step 0: Find out what the window systems do (no code kept)

Four things in §3 rest on the windowing library's documentation and source, not on observation.
With a throwaway patch that binds each call to a key in the player, on Wayland and through
XWayland, record:

1. **Fullscreen at runtime.** The window is created with `with_resizable(false)`. Whether
   `set_fullscreen` takes effect both ways, which `Resized` events follow, and what
   `window.fullscreen()` returns after each. Also after the window manager's own fullscreen
   shortcut.
2. **The size after leaving fullscreen**, for a window that started with `windowed = false`.
   §3.4 assumes it comes back at the design resolution.
3. **Confinement and focus.** What `set_cursor_grab(Confined)` returns. Whether the pointer can
   leave after switching to another window. Whether `Focused(false)` and `Focused(true)` arrive
   on switching away and back, and on minimize and restore.
4. **Present modes.** Whether the surface offers `IMMEDIATE`, and so whether a vsync request can
   change anything on this machine.

**Verification:** the findings are written into this step's Resolution, with the commit, the
compositor and the driver. Where a finding contradicts §3, §3 is corrected before Step 1 starts.
Known candidates: a `request_inner_size` after leaving fullscreen (item 2), and another trigger
than `Focused(true)` for applying confinement again (item 3).

### Step 1: `PlayerControl` (`surge-sdk`, nothing uses it)

Add `PlayerRequest`, `WindowState` and `PlayerControl` (§3.1) in a new `surge-sdk/src/control.rs`
and re-export them. `PlayerRequest` and `WindowState` derive `Serialize` and `Deserialize`.

**Verification:** unit tests in `control_tests.rs`: requests are returned by `take_requests` in
the order they were made; a second `take_requests` returns none; `window_state` returns what `new`
was given and then what `set_window_state` was given; setting the state leaves queued requests in
place. A round trip of every `PlayerRequest` variant and of `WindowState` through `postcard`.

### Step 2: The callbacks take the handle (`surge-sdk`, `surge-player`, every module)

Change the three signatures in `SurgeApp` (§3.1). Then every caller and every implementor:

- `SurgeContext` owns a `PlayerControl`. Its state is set once, from the config
  (`fullscreen = !windowed`, `vsync = renderer.vsync`). It is passed to the three callbacks, and
  the requests are taken and dropped after each.
- `drive` in `surge-sdk/src/dev.rs` owns a `PlayerControl` and passes it. Its requests are taken
  and dropped.
- `RemoteApp` takes the parameter and ignores it.
- The four checked-in modules and the test apps in `dev.rs` and `remote_app.rs` take the
  parameter and ignore it.

Nothing crosses the wire yet and no request has an effect. No module makes one.

**Verification:** `cargo test --workspace` and clippy. The four modules run as before, in dev mode
and as staged release binaries.

### Step 3: The wire carries the state and the requests (`surge-sdk`, `surge-player`)

Change `Request` and `Response` as in §3.8 and bump `WIRE_VERSION`. `drive` sets the state from
each request before the callback and returns the requests in `Response::Turn`. `RemoteApp` sends
`player.window_state()` with each request. It applies a reply in one method, `apply_reply`: the
ops through `apply_ops`, then the requests into `player`, unless the ops faulted.

The requests now reach `SurgeContext` in both modes, where they are still dropped.

**Verification:** the round-trip test in `wire.rs` covers the new fields and a `Turn` with every
request variant. In `dev.rs`, a recording app that makes two requests in `update` and logs
`window_state()`: the reply carries the two requests in order, the app saw the state the `Frame`
carried, and a later frame with another state shows that one. In `remote_app.rs`: `apply_reply`
with valid ops puts the requests into the `PlayerControl` in order, and with an upload that fails
it faults and puts none. The headless reload tests pass at the new wire version.

### Step 4: `plan`, and `Quit` (`surge-player`, `surge-mod-text`)

Add `requests.rs` with `CursorState`, `InEffect`, `Changes` and `plan` (§3.4), for all six kinds.
Add `SurgeContext::apply_requests`, called after each of the three callbacks, with the `quit` row
only. The other changes are computed and not yet applied.

In `surge-mod-text`, Escape requests `Quit`. The module records pressed keys in
`keyboard_event` and turns them into requests in `update`, through a pure function that later
steps extend.

**Verification:** unit tests in `requests_tests.rs`: no requests give no changes; a request equal
to what is in effect gives none; one that differs gives that change only; of two requests of one
kind the last wins, and when the last equals what is in effect there is no change; requests of
different kinds are independent; `Quit` sets `quit`. A test of the module's key function in
`lib_tests.rs`. Manual: Escape closes the player, windowed and with `windowed = false`, in dev mode
and from the staged release binary. The log shows the normal shutdown, and in dev mode no module
process is left behind.

### Step 5: Vsync (`surge-core`, `surge-player`, `surge-mod-text`)

- `surge-core`: move the present-mode choice into `choose_present_mode(vsync, available)`. Store
  the chosen mode in `SwapchainData`. Add `VulkanContext::vsync_active()`.
- `surge-player`: add `RebuildReason::PresentModeChanged`. Apply the `vsync` row of §3.4. Set
  `WindowState::vsync` from `vsync_active()` before each callback.
- `surge-mod-text`: V requests the opposite of `window_state().vsync`, and the module logs the
  state when it changes.

**Verification:** in `image_tests.rs`: vsync on gives `FIFO` whatever is offered; vsync off gives
`IMMEDIATE` when it is offered and `FIFO` when it is not. In `rebuild_tests.rs`: a rebuild for
`PresentModeChanged` alone needs no new canvas when the swapchain is unchanged. Manual: V logs one
rebuild with reason "present mode changed" and "keeping the databases", the module is not asked to
upload again, and its frame counter runs visibly faster with vsync off. Where Step 0 found no
`IMMEDIATE`: the fallback warning appears once, the state stays on, and a second V rebuilds
nothing.

### Step 6: Fullscreen (`surge-player`, `surge-mod-text`)

Apply the `fullscreen` row of §3.4, with whatever Step 0 found necessary after leaving fullscreen.
Set `WindowState::fullscreen` from the window before each callback. In `surge-mod-text`, F
requests the opposite of `window_state().fullscreen`.

**Verification:** manual, on Wayland and through XWayland, from a windowed start and from a
`windowed = false` start: F goes to fullscreen and back, repeatedly. The scene is letterboxed in
fullscreen. The window comes back at the design resolution. The module logs the new state within
a few frames, and its clip demonstrations still line up with their frames. No validation message.
After the window manager's own fullscreen shortcut, the logged state follows, or the Resolution
records that it does not on that platform.

### Step 7: The cursor (`surge-player`, `surge-mod-text`)

- Apply the three cursor rows of §3.4. `SurgeContext` holds the `CursorState` that was last
  asked for.
- Reset the cursor on the transition into the faulted state and on a reload (§3.6).
- Handle `WindowEvent::Focused` as in §3.6, or as Step 0 found necessary.
- `surge-mod-text`: C steps through a short list of icons, H hides and shows the cursor, G
  confines and releases it.

The reset is a pure function too: given a `CursorState`, the changes that bring it to the default.

**Verification:** unit tests for the reset: a default state gives no changes, and any other state
gives exactly the changes that differ. Manual: each icon shows. The cursor is hidden over the
window only. A confined cursor cannot leave the window, can leave after switching to another
window, and is confined again on switching back. With the cursor hidden and confined, kill the
module process: the cursor is back and free, and the title shows the crash. F5 then starts the
module with the default cursor. A press of G where confinement is not supported logs one warning.

### Step 8: The legend and the docs (`surge-mod-text`, README)

`surge-mod-text` draws a legend: one line per key. The fullscreen and vsync lines show
`window_state()`, so a fallback or a change made by the window manager is visible. The cursor
lines show what the module last asked for. The module's header comment describes the keys.

The README describes `PlayerControl` where it describes the module API: the six requests, the
rules of §3.2 and the two ways of §3.7. Its configuration table says that `windowed` and `vsync`
are start values. Its line for `surge-mod-text` is updated.

**Verification:** by a person at the window, windowed and with `windowed = false`: the legend
follows every key of Steps 4 to 7, and the other three modules run as before. `cargo test
--workspace` and clippy pass.

## 5. Self-critique

- **No test sees a window.** `plan`, the reset, the present-mode choice and the wire are tested.
  Every call to the window, and the order of events that follows it, is checked by hand on two
  window systems. A regression there is invisible to CI.
- **Windows is not checked at all**, unless a machine is at hand in Step 0. What §3 says about it
  is read from the windowing library's source.
- **Every module pays for a parameter most will ignore.** Three signatures break in every module,
  again. The clip plan and the draw-order plan broke struct literals; this one breaks callbacks.
- **Two objects per callback now, and no rule for a third.** The next concern that is neither
  drawing nor window control either becomes a third parameter or makes `PlayerControl` the place
  for everything else.
- **A key press cannot make a request.** Every module that reacts to input keeps a list or a flag
  between `keyboard_event` and `update`. The example in §3.1 is that boilerplate.
- **The module is told of a failure for two requests out of six.** A cursor request that the
  platform refuses is a warning in the player's log. A module that scrolls at the window's edge
  cannot know that confinement did not happen.
- **The state is late by design.** It is from before the callback, and fullscreen takes frames to
  arrive. A menu that draws from its own last request instead will show a state that is not true.
  The API does not stop it.
- **`fullscreen` is what the windowing library believes.** Whether that follows a change made by
  the window manager is a question for Step 0, and the answer may differ per platform.
- **Where `IMMEDIATE` is missing, vsync off is a rebuild for nothing.** The first request rebuilds
  the swapchain, falls back, and leaves the state as it was. The module sees a toggle that does
  not toggle and has no way to know in advance.
- **Vsync off without a cap spins the loop.** With `cap_fps = false` in the config, a module that
  turns vsync off runs as fast as the machine allows and cannot set a cap.
- **A fullscreen change uploads the module's art again.** The hitch grows with the module. The
  cure is textures that survive a swapchain rebuild, which is not this plan.
- **Applying confinement again depends on an event that may not come.** The player's own resize
  handling already notes that a restore is not guaranteed to deliver `Focused(true)`
  (`lib.rs:413`). If it does not, the cursor stays free until the next focus change.
- **The close button still closes without asking.** A module with unsaved state gets `on_unload`
  and no chance to object. That needs an event to the module and an answer back.
- **The caller's half of `PlayerControl` is public.** A module can call `take_requests` and throw
  its own requests away, or `set_window_state` and read its own invention. The SDK is an API, not
  a boundary, and this is one more place where that shows.
- **Steps 2 and 3 are states where a request vanishes silently.** They exist so that the
  signature change, the wire change and the first behaviour are three commits. No checked-in
  module makes a request before Step 4.
- **`CursorIcon` on the wire is a dependency's enum.** Its encoding changes when the windowing
  library adds a variant in the middle. The same is true today of `MouseButton` and the key types,
  and `WIRE_VERSION` does not cover it.

## 6. Open decisions

Each has a proposed default, which the plan above assumes.

1. **The names.** `PlayerControl`, `PlayerRequest`, `WindowState`, and `player` for the parameter.
   "Player" is the engine's word for the host process, but a module may have a type of that name
   for something else.
2. **One `request(PlayerRequest)` method**, not one method per request. A new request then adds a
   variant and no method. Convenience methods can be added later without breaking anything.
3. **`WindowState` holds `fullscreen` and `vsync` only.** Adding `cursor_confined` would tell a
   module that confinement failed (§5), at two more bytes on the wire.
4. **The reply is `Response::Turn { ops, requests }`**, not a `requests` field inside
   `CanvasOps`. The field would save renaming a variant that many tests match on.
5. **The cursor resets on a fault and on a reload; fullscreen and vsync do not** (§3.6).
6. **The player releases confinement on focus loss by itself** and does not tell the module.
7. **A vsync request is compared with the wanted value**, not the observed one (§3.4).
8. **Fullscreen is borderless, on the monitor the window is on.** No exclusive mode and no choice
   of monitor.
9. **The FPS cap stays in the config.** A `SetFpsCap(Option<u32>)` request would remove one item
   from §5 and is small, but it is not window control and nothing has asked for it yet.
10. **The engine persists nothing** (§3.7).
11. **Step 0 is a spike with no commit.** The alternative is to start at Step 1 and find out in
    Steps 6 and 7, at the price of perhaps redoing them.
