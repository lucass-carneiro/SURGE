use canvas::Canvas;
use sc::vulkan::{VulkanContext, font_database::FontDatabase, sprite_database as spd};
use std::{
    cell::RefCell,
    error::Error,
    fmt::Display,
    process::ExitCode,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use surge_core::{self as sc};
use surge_sdk::{SurgeApp, config::EngineConfig};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Fullscreen, Window, WindowId},
};

mod canvas;
mod rebuild;

use rebuild::{PendingRebuild, RebuildReason};

type PlayerError = Box<dyn Error>;

/// The `CreateInfo` both databases are built from, at startup and whenever they are rebuilt.
fn create_info(config: &EngineConfig) -> spd::CreateInfo {
    spd::CreateInfo {
        blending_mode: spd::BlendingMode::Alpha,
        texture_filtering_mode: spd::TextureFilteringMode::Linear,
        texture_filtering_level: spd::TextureFilteringLevel::X4,
        max_sprites: config.budgets.max_sprites,
        max_textures: config.budgets.max_textures,
        max_glyphs: config.budgets.max_glyphs,
        max_fonts: config.budgets.max_fonts,
        window_width: config.resolution.width as f32,
        window_height: config.resolution.height as f32,
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

struct SurgeContext {
    window: Option<Arc<Window>>,
    vulkan_context: Option<Rc<RefCell<VulkanContext>>>,
    sprite_database: Option<spd::SpriteDatabase>,
    font_database: Option<FontDatabase>,
    engine_config: EngineConfig,
    startup_app: Box<dyn SurgeApp>,
    frame_timer: Instant,
    last_update_call_timer: Instant,
    pause_rendering: bool,
    // True while `about_to_wait` is sleeping (paused or faulted), so the first frame after
    // waking can discard the time spent asleep instead of handing it to `update` as `dt`.
    was_idle: bool,
    pending_rebuild: PendingRebuild,
    /// Whether the window title currently carries the crash suffix, so the transition into and
    /// out of the faulted state is acted on once rather than every frame.
    crash_shown: bool,
    // The window's observed size in physical pixels: what the swapchain is rebuilt at, and what
    // dedups redundant Resized events. This is NOT config.resolution, which is the fixed design
    // resolution and must never be overwritten by the window manager.
    last_window_size: PhysicalSize<u32>,
    /// The first fatal error hit inside an event-loop callback. Callbacks cannot return errors,
    /// so the loop is asked to exit and `run` hands this back to the caller afterwards.
    error: Option<PlayerError>,
}

impl SurgeContext {
    /// Records `err` as the reason the player is stopping and leaves the event loop. Only the
    /// first error is kept: later ones are usually fallout from it.
    fn fail(&mut self, event_loop: &ActiveEventLoop, err: PlayerError) {
        if self.error.is_none() {
            self.error = Some(err);
        } else {
            log::error!("{err}");
        }
        event_loop.exit();
    }

    /// Brings up Vulkan and the sprite database for `window`.
    fn init_graphics(
        &mut self,
        event_loop: &ActiveEventLoop,
        window: &Arc<Window>,
    ) -> Result<(), PlayerError> {
        let context = Rc::new(RefCell::new(sc::vulkan::VulkanContext::new(
            event_loop,
            window,
            &self.engine_config,
        )?));

        let create_info = create_info(&self.engine_config);
        let databases = spd::SpriteDatabase::new(context.clone(), create_info)
            .and_then(|sprites| Ok((sprites, FontDatabase::new(context.clone(), create_info)?)));

        match databases {
            Ok((sprites, fonts)) => {
                self.sprite_database = Some(sprites);
                self.font_database = Some(fonts);
                self.vulkan_context = Some(context);
                Ok(())
            }
            Err(e) => {
                // `exiting` only tears down a stored context, and this one is dropped here, while
                // the window is still alive: destroy its swapchain now so the device is not
                // destroyed with the swapchain still live.
                if let Err(destroy_err) = context.borrow_mut().destroy_swapchain() {
                    log::error!("{destroy_err}");
                }
                Err(e.into())
            }
        }
    }

    /// One tick of the game loop; see `about_to_wait`.
    fn frame(&mut self, event_loop: &ActiveEventLoop) -> Result<(), PlayerError> {
        // Once a fatal error is recorded the loop is already exiting; a tick that still slips in
        // before it does must not touch Vulkan state again.
        if self.error.is_some() {
            return Ok(());
        }

        // A faulted module freezes the window on its last presented frame: nothing is acquired,
        // drawn or presented until a reload clears the fault.
        let faulted = self.startup_app.is_faulted();
        if faulted != self.crash_shown {
            self.crash_shown = faulted;
            let mut title = self.engine_config.window.name.clone();
            if faulted {
                log::error!("module crashed; frames are suspended until it is reloaded (F5)");
                title.push_str(" — MODULE CRASHED");
            }
            if let Some(window) = &self.window {
                window.set_title(&title);
            }
        }

        // While there is nothing to render, sleep until the next window event instead of
        // spinning: every way out of these states (F5, resize) arrives as an event.
        // A fault discovered inside `update()` below returns with `Poll` still set, so the
        // next tick still gets here to update the title before going to sleep.
        if faulted || self.pause_rendering {
            event_loop.set_control_flow(ControlFlow::Wait);
            self.was_idle = true;
            return Ok(());
        }
        event_loop.set_control_flow(ControlFlow::Poll);
        if self.was_idle {
            // Time spent paused or faulted is not simulation time.
            self.last_update_call_timer = Instant::now();
            self.was_idle = false;
        }

        // Reinitialize if necessary
        if self.pending_rebuild.is_pending() {
            log::info!("Recreating swapchain ({})", self.pending_rebuild);

            let swapchain_changed = self
                .vulkan_context
                .as_mut()
                .unwrap()
                .borrow_mut()
                .recreate_swapchain(&self.engine_config, self.last_window_size)?;

            if self.pending_rebuild.needs_new_canvas(swapchain_changed) {
                let context = self.vulkan_context.as_ref().unwrap().clone();
                let create_info = create_info(&self.engine_config);
                self.sprite_database =
                    Some(spd::SpriteDatabase::new(context.clone(), create_info)?);
                self.font_database = Some(FontDatabase::new(context, create_info)?);

                let mut composite = Canvas {
                    sprites: self.sprite_database.as_mut().unwrap(),
                    fonts: self.font_database.as_mut().unwrap(),
                };
                self.startup_app.on_swapchain_recreate(&mut composite);
            } else {
                log::info!("Swapchain format and extent are unchanged, keeping the databases");
            }

            self.pending_rebuild.clear();
        }

        // Acquire swapchain image. This must happen (and wait on the frame's fence)
        // before app.update(), since update() writes this frame's instance SSBO and
        // the fence is what guarantees the GPU is done reading that same buffer.
        let mut swpc_img_data = match self
            .vulkan_context
            .as_mut()
            .unwrap()
            .borrow_mut()
            .request_swpc_img()?
        {
            Some(data) => data,
            None => {
                // Swapchain is out of date (e.g. resize, monitor/DPI change, compositor
                // restart) - there is no valid image to render into this tick.
                self.pending_rebuild
                    .request(RebuildReason::AcquireOutOfDate);
                return Ok(());
            }
        };

        if swpc_img_data.suboptimal {
            self.pending_rebuild
                .request(RebuildReason::AcquireSuboptimal);
        }

        // Call startup app update
        // Measured start to start, so the time spent inside `update` itself counts as frame time.
        let update_start = Instant::now();
        let dt = (update_start - self.last_update_call_timer).as_secs_f32();
        self.last_update_call_timer = update_start;
        let mut composite = Canvas {
            sprites: self.sprite_database.as_mut().unwrap(),
            fonts: self.font_database.as_mut().unwrap(),
        };
        self.startup_app.update(dt, &mut composite);

        // A fault is only discovered inside `update()`, i.e. after the acquire above. Presenting
        // this frame would replace the last good image with an empty one, so drop it instead: the
        // acquired image, its semaphore and the reset fence are all discarded by the swapchain
        // recreate that the reload clearing this fault always schedules.
        if self.startup_app.is_faulted() {
            return Ok(());
        }

        // Begin command recording
        self.vulkan_context
            .as_ref()
            .unwrap()
            .borrow()
            .cmd_begin(swpc_img_data.index)?;

        // Begin rendering
        self.vulkan_context
            .as_ref()
            .unwrap()
            .borrow()
            .cmd_render_begin(swpc_img_data.index, &self.engine_config);

        // Draw sprites, then text on top (text draws second so it wins equal-z ties, §3.3).
        self.sprite_database.as_mut().unwrap().draw()?;
        self.font_database.as_mut().unwrap().draw()?;

        // End rendering
        self.vulkan_context
            .as_ref()
            .unwrap()
            .borrow()
            .cmd_render_end();

        // End command recording
        self.vulkan_context
            .as_ref()
            .unwrap()
            .borrow()
            .cmd_end(swpc_img_data.index)?;

        // Submit command buffer
        self.vulkan_context
            .as_ref()
            .unwrap()
            .borrow()
            .cmd_submit()?;

        // Present
        let present_out_of_date = self
            .vulkan_context
            .as_ref()
            .unwrap()
            .borrow_mut()
            .present_swpc(&mut swpc_img_data)?;

        if present_out_of_date {
            self.pending_rebuild
                .request(RebuildReason::PresentOutOfDate);
        } else if swpc_img_data.suboptimal {
            self.pending_rebuild
                .request(RebuildReason::PresentSuboptimal);
        }

        // FPS Cap.
        let desired_frame_time = 1.0 / (self.engine_config.renderer.fps_cap as f64);
        let frame_time = self.frame_timer.elapsed().as_secs_f64();

        if !self.engine_config.renderer.vsync
            && self.engine_config.renderer.cap_fps
            && (frame_time < desired_frame_time)
        {
            std::thread::sleep(Duration::from_secs_f64(desired_frame_time - frame_time));
        }

        Ok(())
    }
}

impl ApplicationHandler for SurgeContext {
    /// Game loop start
    fn new_events(&mut self, _: &ActiveEventLoop, _: winit::event::StartCause) {
        self.frame_timer = Instant::now();
    }

    /// Game loop body
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(err) = self.frame(event_loop) {
            self.fail(event_loop, err);
        }
    }

    /// Game loop startup
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Init window
        if self.window.is_none() && self.vulkan_context.is_none() {
            log::info!("Creating SURGE window");

            let primary_monitor_handle = event_loop.primary_monitor();

            let window_attributes = Window::default_attributes()
                .with_title(self.engine_config.window.name.clone())
                .with_fullscreen(if self.engine_config.window.windowed {
                    None
                } else {
                    Some(Fullscreen::Borderless(primary_monitor_handle))
                })
                .with_resizable(false)
                .with_inner_size(PhysicalSize::new(
                    self.engine_config.resolution.width,
                    self.engine_config.resolution.height,
                ));

            let window = match event_loop.create_window(window_attributes) {
                Ok(window) => Arc::new(window),
                Err(e) => {
                    self.fail(
                        event_loop,
                        format!("Unable to create SURGE window: {e}").into(),
                    );
                    return;
                }
            };

            // The compositor may already have given the window a size other than the requested
            // one, and that is the size the first swapchain is built at.
            self.last_window_size = window.inner_size();

            match self.init_graphics(event_loop, &window) {
                Ok(()) => {
                    self.window = Some(window);

                    // Load startup app
                    let mut composite = Canvas {
                        sprites: self.sprite_database.as_mut().unwrap(),
                        fonts: self.font_database.as_mut().unwrap(),
                    };
                    self.startup_app.on_load(&mut composite);
                }
                Err(e) => self.fail(event_loop, e),
            }
        }
    }

    /// Game loop Shutdown
    fn exiting(&mut self, _: &ActiveEventLoop) {
        log::info!("Closing SURGE window");
        self.startup_app.on_unload();

        // We need to destroy the swapchain here because Winit
        // drops the surface before we have a chance to drop the Vulkan context.
        // We can't have this, so we must destroy the swapchain before Winit drops
        // the window surface. There is no context to tear down if start-up failed.
        if let Some(context) = &self.vulkan_context
            && let Err(e) = context.borrow_mut().destroy_swapchain()
        {
            self.error.get_or_insert_with(|| e.into());
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                log::info!(
                    "Resizing window ({},{}) -> ({},{})",
                    self.last_window_size.width,
                    self.last_window_size.height,
                    size.width,
                    size.height
                );

                if size.width == 0 || size.height == 0 {
                    if !self.pause_rendering {
                        log::info!("Pausing (window has no area)");
                        self.pause_rendering = true;
                    }
                    return;
                }

                // Any non-zero size is the way out of a minimize-pause. Focus is deliberately
                // not involved: a restore is not guaranteed to deliver `Focused(true)`, and a
                // window that never took focus must still render.
                if self.pause_rendering {
                    log::info!("Resuming");
                    self.pause_rendering = false;
                }

                if size != self.last_window_size {
                    // The window changed size (e.g. compositor-imposed resize, DPI change), so
                    // the swapchain must be rebuilt at the new size. engine_config.resolution is
                    // untouched: it stays the fixed design resolution.
                    self.last_window_size = size;

                    // An out-of-date present can arrive before this event, and the rebuild it
                    // causes already takes the new size from a surface that reports its own.
                    let already_sized = self.vulkan_context.as_ref().is_some_and(|ctx| {
                        let extent = ctx.borrow().swapchain_extent();
                        extent.width == size.width && extent.height == size.height
                    });
                    if !already_sized {
                        self.pending_rebuild.request(RebuildReason::WindowResized);
                    }
                }
            }
            WindowEvent::KeyboardInput {
                device_id,
                event,
                is_synthetic,
            } => {
                // Throwaway dev reload key: handled here, never forwarded to the module.
                if event.physical_key == PhysicalKey::Code(KeyCode::F5) {
                    if event.state == ElementState::Pressed && !event.repeat {
                        log::info!("Reloading module");
                        if self.startup_app.reload() {
                            self.pending_rebuild.request(RebuildReason::ModuleReload);
                        }
                    }
                    return;
                }

                // winit's KeyEvent is not constructible outside winit, so the module
                // interface takes the SDK's mirror of its public fields.
                let event = surge_sdk::KeyEvent {
                    physical_key: event.physical_key,
                    logical_key: event.logical_key,
                    text: event.text.map(|text| text.to_string()),
                    location: event.location,
                    state: event.state,
                    repeat: event.repeat,
                };
                self.startup_app
                    .keyboard_event(device_id, event, is_synthetic);
            }
            WindowEvent::MouseInput {
                device_id,
                state,
                button,
            } => {
                self.startup_app
                    .mouse_button_event(device_id, state, button);
            }
            WindowEvent::MouseWheel {
                device_id,
                delta,
                phase,
            } => {
                self.startup_app.mouse_wheel_event(device_id, delta, phase);
            }
            WindowEvent::CursorMoved {
                device_id,
                position,
            } => {
                // Before graphics exist there is no swapchain to map through; nothing is drawn
                // yet either, so the event has nothing to hit.
                let Some(ctx) = &self.vulkan_context else {
                    return;
                };
                let extent = ctx.borrow().swapchain_extent();
                let resolution = &self.engine_config.resolution;
                let position = spd::window_to_design(
                    resolution.width as f32,
                    resolution.height as f32,
                    extent,
                    position.x,
                    position.y,
                );
                self.startup_app.cursor_moved_event(device_id, position);
            }
            _ => (),
        }
    }
}

/// Runs `app` in a window configured by `config` until the window closes.
///
/// Owns process-wide startup (logo, logger), so it must be the first thing in the process to
/// touch `log`, and it may only be called once.
///
/// Returns the process exit code: success after a normal close, failure (with the error logged)
/// if start-up or a frame hit a fatal error.
pub fn run(app: Box<dyn SurgeApp>, engine_config: EngineConfig) -> ExitCode {
    match run_loop(app, engine_config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Reports a fatal error from before `run` could set up logging (config parsing, module
/// spawning) on stderr and returns the failure exit code.
pub fn fail(err: impl Display) -> ExitCode {
    eprintln!("SURGE Error: {err}");
    ExitCode::FAILURE
}

fn run_loop(app: Box<dyn SurgeApp>, engine_config: EngineConfig) -> Result<(), PlayerError> {
    /********
     * Logo *
     ********/
    sc::cli::print_logo();

    /*****************
     * Logger set-up *
     *****************/
    surge_sdk::init_env_logger();

    /*******************
     * Init event loop *
     *******************/
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);

    /******************
     * Engine context *
     ******************/
    let initial_size = PhysicalSize::new(
        engine_config.resolution.width,
        engine_config.resolution.height,
    );

    let mut ctx = SurgeContext {
        window: None,
        vulkan_context: None,
        sprite_database: None,
        font_database: None,
        engine_config,
        startup_app: app,
        frame_timer: Instant::now(),
        last_update_call_timer: Instant::now(),
        pause_rendering: false,
        was_idle: false,
        pending_rebuild: PendingRebuild::default(),
        crash_shown: false,
        last_window_size: initial_size,
        error: None,
    };

    /*************
     * Main Loop *
     *************/
    event_loop.run_app(&mut ctx)?;

    match ctx.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
