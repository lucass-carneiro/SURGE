use super::*;
use surge_sdk::config::{
    BudgetsConfig, ClearColorConfig, RendererConfig, ResolutionConfig, StartupAppConfig,
    WindowConfig,
};

fn config(budgets: BudgetsConfig) -> EngineConfig {
    EngineConfig {
        window: WindowConfig {
            name: "t".into(),
            windowed: true,
        },
        resolution: ResolutionConfig {
            width: 640,
            height: 360,
        },
        renderer: RendererConfig {
            vsync: false,
            cap_fps: false,
            fps_cap: 60,
        },
        clear_color: ClearColorConfig {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
        startup_app: StartupAppConfig {
            app_folder: ".".into(),
            app_name: "x".into(),
        },
        budgets,
    }
}

#[test]
fn create_info_copies_budgets_and_resolution() {
    let info = create_info(&config(BudgetsConfig {
        max_sprites: 1234,
        max_textures: 7,
        max_glyphs: 567,
        max_fonts: 3,
    }));

    assert_eq!(info.max_sprites, 1234);
    assert_eq!(info.max_textures, 7);
    assert_eq!(info.max_glyphs, 567);
    assert_eq!(info.max_fonts, 3);
    assert_eq!(info.window_width, 640.0);
    assert_eq!(info.window_height, 360.0);
}
