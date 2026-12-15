//! A small module that renders text, exercising the full shaping → wire → rasterization → atlas →
//! draw path end to end. It draws a few fixed sample lines at different sizes, anchors and colors,
//! and a per-frame counter whose changing digits push new glyphs through the atlas cache at
//! runtime.
//!
//! It also shows clip rectangles on both instanced-quad paths:
//!
//! - A column of text lines scrolls up behind a fixed clip rectangle, so glyphs are cut mid-height
//!   at its top and bottom edges. The lines that start below the rectangle use glyphs that no other
//!   text uses at that size, so each of them is first looked up while it is culled.
//! - A sprite larger than a second clip rectangle drifts behind it and is cut at every edge.
//!
//! A frame of sprites surrounds each rectangle, its inner edge at the rectangle's own design
//! coordinates, so a clip that is offset or scaled wrongly shows as a cut that misses the frame.
//! The clip edges sit on half-pixel coordinates, so at the design resolution pixel centres lie
//! exactly on them. Space pauses and resumes the scrolling.

use surge_sdk::{
    ClipRect, Font, InstanceInfo, KeyEvent, SpriteCanvas, SurgeApp, TextAnchor, TextCanvasExt,
    nalgebra::{Vector2, Vector4},
    winit::{
        event::{DeviceId, ElementState},
        keyboard::{KeyCode, PhysicalKey},
    },
};

const MODULE_NAME: &str = "surge-mod-text";
const FONT_ASSET: &str = "fonts/NotoSans-Regular.ttf";
const WHITE_ASSET: &str = "white.png";
const FACE_ASSET: &str = "awesomeface.png";

const WHITE: Vector4<f32> = Vector4::new(0.92, 0.92, 0.95, 1.0);
const TEAL: Vector4<f32> = Vector4::new(0.30, 0.80, 0.75, 1.0);
const AMBER: Vector4<f32> = Vector4::new(0.98, 0.75, 0.25, 1.0);
const GREY: Vector4<f32> = Vector4::new(0.55, 0.55, 0.60, 1.0);
const FRAME_COLOR: Vector4<f32> = Vector4::new(0.85, 0.30, 0.35, 1.0);

/// Depth increases towards the viewer. Text is in front of the frames, so text that bleeds past
/// its clip shows on top of the frame instead of hiding behind it.
const TEXT_Z: f32 = 0.5;
const FRAME_Z: f32 = 0.25;
const FACE_Z: f32 = 0.1;

/// Thickness of the frame drawn around each clip rectangle, in design pixels.
const FRAME_THICKNESS: f32 = 4.0;

/// The clip rectangle of the scrolling text. Every edge is on a half-pixel coordinate.
const TEXT_CLIP: ClipRect = ClipRect {
    min: Vector2::new(40.5, 230.5),
    max: Vector2::new(400.5, 530.5),
};

/// The clip rectangle of the drifting sprite. Every edge is on a half-pixel coordinate.
const FACE_CLIP: ClipRect = ClipRect {
    min: Vector2::new(460.5, 230.5),
    max: Vector2::new(760.5, 530.5),
};

/// The drifting sprite is this much larger than its clip rectangle on each axis, so it is always
/// cut on at least two sides.
const FACE_SIZE: f32 = 420.0;
/// Radius of the circle the sprite's centre moves on, in design pixels.
const FACE_DRIFT_RADIUS: f32 = 90.0;
/// Angular speed of the drift, in radians per second.
const FACE_DRIFT_SPEED: f32 = 0.6;

/// Pixel size of the scrolling lines. No other text in this module uses it, so the glyph cache
/// holds nothing at this size that the scrolling lines did not put there themselves.
const SCROLL_PX: f32 = 26.0;
/// Vertical distance between two scrolling lines, in design pixels.
const SCROLL_PITCH: f32 = 34.0;
/// Scroll speed, in design pixels per second.
const SCROLL_SPEED: f32 = 20.0;
/// Horizontal inset of the scrolling lines inside their clip rectangle.
const SCROLL_INSET: f32 = 8.0;

/// The scrolling lines, top to bottom at scroll offset zero.
///
/// The lines before [`FIRST_HIDDEN_LINE`] use lowercase letters and spaces only, and start inside
/// the rectangle or just above it. The lines from it on use no lowercase letter, and start wholly
/// below the rectangle, so every one of their glyphs is first looked up while it is culled. A
/// glyph that was culled on its first lookup must still be drawn correctly once it scrolls in.
/// Some lines are wider than the rectangle, so they are also cut at its right edge.
const SCROLL_LINES: [&str; 16] = [
    "the quick brown fox jumps over the lazy dog",
    "these lines scroll up",
    "through a fixed clip rectangle",
    "glyphs are cut mid height",
    "at the top and the bottom edge",
    "the cut is one straight line",
    "and it does not move",
    "while the text scrolls",
    "the red frame marks the clip and the text never crosses it",
    "the lines below have not been seen yet",
    "FIRST SEEN WHILE CULLED",
    "0123456789",
    "SPHINX OF BLACK QUARTZ, JUDGE MY VOW!",
    "#$%&()*+-/<=>@[]{}",
    "QUIET? NO: \"WHY\" AND 'HOW' ~ 42.",
    "^_^ ALL GLYPHS NEW; END |",
];

/// Index of the first line in [`SCROLL_LINES`] that starts wholly below the clip rectangle. Only
/// the tests read it: they check that the split it names holds.
#[allow(dead_code)]
const FIRST_HIDDEN_LINE: usize = 10;

pub struct AppText {
    /// Re-registered in `on_load` and `on_swapchain_recreate`, because the player restarts font
    /// ids at 0 whenever it rebuilds its font database. `None` only before the first load.
    font: Option<Font>,
    /// Texture ids of the solid white texture and the face, re-uploaded with the font. `None` if
    /// the upload failed.
    textures: Option<Textures>,
    /// Frames drawn so far, shown as a live counter.
    frame_counter: u64,
    /// Seconds of animation so far. It stands still while the demo is paused.
    time: f32,
    /// Toggled by Space.
    paused: bool,
}

#[derive(Clone, Copy)]
struct Textures {
    white: usize,
    face: usize,
}

#[unsafe(no_mangle)]
pub fn surge_register_app() -> Box<dyn SurgeApp> {
    Box::new(AppText {
        font: None,
        textures: None,
        frame_counter: 0,
        time: 0.0,
        paused: false,
    })
}

fn load_font(canvas: &mut dyn SpriteCanvas) -> Option<Font> {
    let path = surge_sdk::resolve_asset_path(MODULE_NAME, FONT_ASSET);
    match Font::load(canvas, path.to_str().unwrap()) {
        Ok(font) => Some(font),
        Err(e) => {
            log::error!("failed to load font `{}`: {e}", path.display());
            None
        }
    }
}

fn upload_texture(canvas: &mut dyn SpriteCanvas, asset: &str) -> Option<usize> {
    let path = surge_sdk::resolve_asset_path(MODULE_NAME, asset);
    match canvas.upload_texture(path.to_str().unwrap()) {
        Ok(id) => Some(id),
        Err(e) => {
            log::error!("failed to upload texture `{}`: {e}", path.display());
            None
        }
    }
}

fn load_textures(canvas: &mut dyn SpriteCanvas) -> Option<Textures> {
    let white = upload_texture(canvas, WHITE_ASSET)?;
    let face = upload_texture(canvas, FACE_ASSET)?;
    Some(Textures { white, face })
}

/// The top-left corner of scrolling line `index` when the column has scrolled up by `scroll`
/// design pixels.
///
/// The column wraps: a line that leaves the top of the cycle comes back at its bottom. The cycle
/// starts one pitch above the clip rectangle, so at scroll offset zero line 0 is just above the
/// rectangle and line 1 is at its top edge.
fn scroll_line_origin(index: usize, scroll: f32) -> Vector2<f32> {
    let cycle = SCROLL_PITCH * SCROLL_LINES.len() as f32;
    let offset = (index as f32 * SCROLL_PITCH - scroll).rem_euclid(cycle);
    Vector2::new(
        TEXT_CLIP.min.x + SCROLL_INSET,
        TEXT_CLIP.min.y - SCROLL_PITCH + offset,
    )
}

/// Four bars of `thickness` around `rect`, outside it, with their inner edges at the rectangle's
/// own coordinates.
fn frame_instances(rect: &ClipRect, thickness: f32, texture_id: usize) -> [InstanceInfo; 4] {
    let size = rect.max - rect.min;
    let bar = |position: Vector2<f32>, scale: Vector2<f32>| InstanceInfo {
        position,
        scale,
        z: FRAME_Z,
        texture_id,
        color_multiplier: FRAME_COLOR,
        subtexture_info: None,
        clip: None,
    };
    [
        // Top and bottom span the corners.
        bar(
            Vector2::new(rect.min.x - thickness, rect.min.y - thickness),
            Vector2::new(size.x + 2.0 * thickness, thickness),
        ),
        bar(
            Vector2::new(rect.min.x - thickness, rect.max.y),
            Vector2::new(size.x + 2.0 * thickness, thickness),
        ),
        // Left and right fill the height between them.
        bar(
            Vector2::new(rect.min.x - thickness, rect.min.y),
            Vector2::new(thickness, size.y),
        ),
        bar(
            Vector2::new(rect.max.x, rect.min.y),
            Vector2::new(thickness, size.y),
        ),
    ]
}

impl AppText {
    fn draw_samples(&self, font: &Font, canvas: &mut dyn SpriteCanvas) {
        // Title, horizontally centered near the top.
        let title = font.shape("SURGE text", 64.0);
        canvas.draw_text(
            &title,
            Vector2::new(400.0, 12.0),
            TextAnchor::TopCenter,
            WHITE,
            TEXT_Z,
        );

        // Left- and right-anchored lines against the window edges, to show the anchor math.
        let left = font.shape("anchored left", 28.0);
        canvas.draw_text(
            &left,
            Vector2::new(20.0, 108.0),
            TextAnchor::TopLeft,
            WHITE,
            TEXT_Z,
        );

        let right = font.shape("anchored right", 28.0);
        canvas.draw_text(
            &right,
            Vector2::new(780.0, 108.0),
            TextAnchor::TopRight,
            WHITE,
            TEXT_Z,
        );

        // A colored line in a different size.
        let colored = font.shape("colored glyphs", 40.0);
        canvas.draw_text(
            &colored,
            Vector2::new(400.0, 150.0),
            TextAnchor::TopCenter,
            TEAL,
            TEXT_Z,
        );

        // A live counter: its changing digits keep producing cache hits (and a few early misses)
        // in the glyph atlas while the demo runs.
        let counter = font.shape(&format!("frame: {}", self.frame_counter), 32.0);
        canvas.draw_text(
            &counter,
            Vector2::new(TEXT_CLIP.min.x, 548.0),
            TextAnchor::TopLeft,
            AMBER,
            TEXT_Z,
        );

        let hint = font.shape("space: pause", 20.0);
        canvas.draw_text(
            &hint,
            Vector2::new(FACE_CLIP.max.x, 556.0),
            TextAnchor::TopRight,
            GREY,
            TEXT_Z,
        );
    }

    fn draw_scrolling_text(&self, font: &Font, canvas: &mut dyn SpriteCanvas) {
        let scroll = self.time * SCROLL_SPEED;
        // Every line is submitted every frame, also those wholly outside the rectangle: the
        // player culls them, and the first lookup of a hidden line's glyphs happens while culled.
        for (index, line) in SCROLL_LINES.iter().enumerate() {
            let shaped = font.shape(line, SCROLL_PX);
            canvas.draw_text_clipped(
                &shaped,
                scroll_line_origin(index, scroll),
                TextAnchor::TopLeft,
                WHITE,
                TEXT_Z,
                TEXT_CLIP,
            );
        }
    }

    fn draw_clipped_sprite(&self, textures: Textures, canvas: &mut dyn SpriteCanvas) {
        let centre = (FACE_CLIP.min + FACE_CLIP.max) / 2.0;
        let angle = self.time * FACE_DRIFT_SPEED;
        let drift = Vector2::new(angle.cos(), angle.sin()) * FACE_DRIFT_RADIUS;
        let half = Vector2::from_element(FACE_SIZE / 2.0);
        canvas.add_instance(&InstanceInfo {
            position: centre + drift - half,
            scale: Vector2::from_element(FACE_SIZE),
            z: FACE_Z,
            texture_id: textures.face,
            color_multiplier: Vector4::from_element(1.0),
            subtexture_info: None,
            clip: Some(FACE_CLIP),
        });
    }
}

impl SurgeApp for AppText {
    fn on_load(&mut self, canvas: &mut dyn SpriteCanvas) {
        log::info!("Text app startup");
        self.font = load_font(canvas);
        self.textures = load_textures(canvas);
    }

    fn on_swapchain_recreate(&mut self, canvas: &mut dyn SpriteCanvas) {
        self.font = load_font(canvas);
        self.textures = load_textures(canvas);
    }

    fn update(&mut self, dt: f32, canvas: &mut dyn SpriteCanvas) {
        self.frame_counter += 1;
        if !self.paused {
            self.time += dt;
        }

        if let Some(textures) = self.textures {
            for rect in [&TEXT_CLIP, &FACE_CLIP] {
                for bar in frame_instances(rect, FRAME_THICKNESS, textures.white) {
                    canvas.add_instance(&bar);
                }
            }
            self.draw_clipped_sprite(textures, canvas);
        }

        if let Some(font) = self.font.as_ref() {
            self.draw_samples(font, canvas);
            self.draw_scrolling_text(font, canvas);
        }
    }

    fn keyboard_event(&mut self, _: DeviceId, event: KeyEvent, _: bool) {
        if event.state == ElementState::Pressed
            && !event.repeat
            && event.physical_key == PhysicalKey::Code(KeyCode::Space)
        {
            self.paused = !self.paused;
        }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
