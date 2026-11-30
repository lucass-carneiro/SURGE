use super::*;

const BASE: &str = r#"
[window]
name = "t"
windowed = true
[resolution]
width = 500
height = 800
[renderer]
vsync = false
cap_fps = true
fps_cap = 60
[clear_color]
r = 0.0
g = 0.0
b = 0.0
a = 1.0
[startup_app]
app_folder = "."
app_name = "x"
"#;

fn config(width: u32, height: u32, cap_fps: bool, fps_cap: u32) -> EngineConfig {
    toml::from_str(&format!(
        r#"
        [window]
        name = "t"
        windowed = true
        [resolution]
        width = {width}
        height = {height}
        [renderer]
        vsync = false
        cap_fps = {cap_fps}
        fps_cap = {fps_cap}
        [clear_color]
        r = 0.0
        g = 0.0
        b = 0.0
        a = 1.0
        [startup_app]
        app_folder = "."
        app_name = "x"
        "#
    ))
    .unwrap()
}

fn with_budgets(section: &str) -> Result<EngineConfig, toml::de::Error> {
    toml::from_str(&format!("{BASE}\n[budgets]\n{section}"))
}

#[test]
fn accepts_valid_config() {
    assert!(config(500, 800, true, 60).validate().is_ok());
}

#[test]
fn rejects_zero_fps_cap_when_capping() {
    assert!(config(500, 800, true, 0).validate().is_err());
}

#[test]
fn ignores_zero_fps_cap_when_not_capping() {
    assert!(config(500, 800, false, 0).validate().is_ok());
}

#[test]
fn rejects_zero_resolution() {
    assert!(config(0, 800, false, 60).validate().is_err());
    assert!(config(500, 0, false, 60).validate().is_err());
}

#[test]
fn missing_budgets_section_uses_defaults() {
    let config: EngineConfig = toml::from_str(BASE).unwrap();
    assert_eq!(config.budgets, BudgetsConfig::default());
    assert_eq!(
        config.budgets,
        BudgetsConfig {
            max_sprites: 4096,
            max_textures: 32,
            max_glyphs: 4096,
            max_fonts: 16,
        }
    );
    assert!(config.validate().is_ok());
}

#[test]
fn empty_budgets_section_uses_defaults() {
    let config = with_budgets("").unwrap();
    assert_eq!(config.budgets, BudgetsConfig::default());
}

#[test]
fn partial_budgets_section_defaults_the_rest() {
    let config = with_budgets("max_sprites = 1000").unwrap();
    assert_eq!(
        config.budgets,
        BudgetsConfig {
            max_sprites: 1000,
            ..BudgetsConfig::default()
        }
    );
    assert!(config.validate().is_ok());
}

#[test]
fn full_budgets_section_is_read() {
    let config =
        with_budgets("max_sprites = 1\nmax_textures = 2\nmax_glyphs = 3\nmax_fonts = 4").unwrap();
    assert_eq!(
        config.budgets,
        BudgetsConfig {
            max_sprites: 1,
            max_textures: 2,
            max_glyphs: 3,
            max_fonts: 4,
        }
    );
    assert!(config.validate().is_ok());
}

#[test]
fn rejects_zero_in_each_budget() {
    for key in ["max_sprites", "max_textures", "max_glyphs", "max_fonts"] {
        let config = with_budgets(&format!("{key} = 0")).unwrap();
        let reason = config.validate().unwrap_err();
        assert!(
            reason.contains(&format!("budgets.{key}")),
            "{key}: {reason}"
        );
    }
}

#[test]
fn rejects_unknown_budget_key() {
    assert!(with_budgets("max_sprite = 4096").is_err());
}

#[test]
fn rejects_negative_budget() {
    assert!(with_budgets("max_sprites = -1").is_err());
}
