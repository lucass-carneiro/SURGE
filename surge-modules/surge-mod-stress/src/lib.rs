use surge_sdk::{
    InstanceInfo, SpriteCanvas, SurgeApp,
    nalgebra::{Vector2, Vector4},
};

mod frame_stats;
mod grid;

use frame_stats::FrameStats;
use grid::grid_columns;

const MODULE_NAME: &str = "surge-mod-stress";
const REPORT_WINDOW_SECONDS: f32 = 2.0;
const SCROLL_SPEED: f32 = 20.0;

/// Fills the sprite budget every frame, so the frame time it logs is the cost of a full budget.
pub struct AppStress {
    /// Horizontal offset of the whole grid, so every frame visibly differs from the last.
    offset: f32,
    stats: FrameStats,
}

#[unsafe(no_mangle)]
pub fn surge_register_app() -> Box<dyn SurgeApp> {
    Box::new(AppStress {
        offset: 0.0,
        stats: FrameStats::new(REPORT_WINDOW_SECONDS),
    })
}

fn upload_assets(canvas: &mut dyn SpriteCanvas) {
    let asset_path = surge_sdk::resolve_asset_path(MODULE_NAME, "awesomeface.png");
    canvas.upload_texture(asset_path.to_str().unwrap()).unwrap();
}

impl SurgeApp for AppStress {
    fn on_load(&mut self, canvas: &mut dyn SpriteCanvas) {
        let info = canvas.get_create_info();
        log::info!(
            "Sprite stress startup: drawing {} sprites per frame",
            info.max_sprites
        );
        upload_assets(canvas);
    }

    fn on_swapchain_recreate(&mut self, canvas: &mut dyn SpriteCanvas) {
        upload_assets(canvas);
    }

    fn update(&mut self, dt: f32, canvas: &mut dyn SpriteCanvas) {
        let info = canvas.get_create_info();
        let count = info.max_sprites;
        let columns = grid_columns(count, info.window_width, info.window_height);
        let cell = info.window_width / columns as f32;

        self.offset = (self.offset + dt * SCROLL_SPEED) % cell;

        let mut instance = InstanceInfo {
            position: Vector2::zeros(),
            scale: Vector2::from_element(cell),
            z: 0.5,
            texture_id: 0,
            color_multiplier: Vector4::from_element(1.0),
            subtexture_info: None,
            clip: None,
        };
        for i in 0..count {
            instance.position = Vector2::new(
                (i % columns) as f32 * cell + self.offset,
                (i / columns) as f32 * cell,
            );
            canvas.add_instance(&instance);
        }

        if let Some(summary) = self.stats.record(dt, count) {
            log::info!("{summary}");
        }
    }
}
