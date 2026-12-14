use super::*;

fn ext(width: u32, height: u32) -> vk::Extent2D {
    vk::Extent2D { width, height }
}

#[test]
fn subtexture_uv_transform_maps_rect_to_normalised_scale_and_offset() {
    let uv = subtexture_uv_transform([100, 50], [200, 25], [400, 100]).unwrap();
    assert_eq!(uv, nalgebra::Vector4::new(0.5, 0.25, 0.25, 0.5));
}

#[test]
fn subtexture_uv_transform_accepts_rect_ending_exactly_on_the_edge() {
    // The shipped 12502x502 sheet's last frame ends at 12500, but a rect may end at 12502.
    assert!(subtexture_uv_transform([12004, 2], [498, 500], [12502, 502]).is_some());
    assert!(subtexture_uv_transform([0, 0], [400, 100], [400, 100]).is_some());
}

#[test]
fn subtexture_uv_transform_rejects_out_of_bounds_and_overflowing_rects() {
    assert!(subtexture_uv_transform([1, 0], [400, 100], [400, 100]).is_none());
    assert!(subtexture_uv_transform([0, 1], [400, 100], [400, 100]).is_none());
    assert!(subtexture_uv_transform([400, 0], [1, 1], [400, 100]).is_none());
    // `origin + extent` overflows u32; must be rejected, not panic in debug builds.
    assert!(subtexture_uv_transform([u32::MAX, 0], [2, 1], [400, 100]).is_none());
}

#[test]
fn letterbox_identity_when_extent_matches_design() {
    assert_eq!(letterbox(500.0, 800.0, ext(500, 800)), (0, 0, 500, 800));
}

#[test]
fn letterbox_pillarboxes_portrait_design_on_landscape_monitor() {
    // 500x800 into 1920x1080: height-bound, scale 1.35 -> 675x1080, centered horizontally.
    assert_eq!(
        letterbox(500.0, 800.0, ext(1920, 1080)),
        (622, 0, 675, 1080)
    );
}

#[test]
fn letterbox_stays_inside_target() {
    for (w, h) in [(1, 1), (7, 3), (3840, 2160), (800, 500)] {
        let (x, y, lw, lh) = letterbox(500.0, 800.0, ext(w, h));
        assert!(x >= 0 && y >= 0);
        assert!(x as u32 + lw <= w && y as u32 + lh <= h, "{w}x{h}");
    }
}

/// Runs a quad's z through the same proj * view * model chain the engine builds at draw time and
/// returns the resulting Vulkan NDC/depth z (post perspective-divide).
fn ndc_z(z: f32, width: f32, height: f32) -> f32 {
    let model = make_model_matrix(
        nalgebra::Vector2::new(0.0f32, 0.0f32),
        nalgebra::Vector2::new(1.0f32, 1.0f32),
        z,
    );
    let view = make_view(nalgebra::Vector2::from_element(0.0f32));
    let proj = make_ortho_projection(width, height);

    let clip = proj * view * model * nalgebra::Vector4::new(0.0f32, 0.0f32, 0.0f32, 1.0f32);

    // Orthographic: w must stay 1, i.e. no perspective divide needed.
    assert!(
        (clip.w - 1.0f32).abs() < 1e-6,
        "orthographic projection introduced a perspective divide: w = {}",
        clip.w
    );

    clip.z
}

#[test]
fn full_z_range_lands_inside_vulkan_depth_bounds() {
    let (width, height) = (500.0f32, 800.0f32);

    // Documented range (CLAUDE.md, make_ortho_projection): z in [0, 1]
    // must map onto Vulkan's valid NDC/depth range [0, 1] in full,
    // not just the [0, 0.5] half the pre-fix GL-convention matrix
    // produced (values above landed in negative NDC and were clipped).
    for &(z, expected_depth) in &[
        (0.00f32, 1.00f32),
        (0.25f32, 0.75f32),
        (0.50f32, 0.50f32),
        (0.75f32, 0.25f32),
        (1.00f32, 0.00f32),
    ] {
        let depth = ndc_z(z, width, height);

        assert!(
            (0.0..=1.0).contains(&depth),
            "z = {z} produced depth {depth}, outside Vulkan's valid [0, 1] range \
             (would be clipped and never rendered)"
        );
        assert!(
            (depth - expected_depth).abs() < 1e-5,
            "z = {z}: expected depth {expected_depth}, got {depth}"
        );
    }
}

#[test]
fn smaller_world_z_draws_in_front() {
    // GREATER_OR_EQUAL depth test + clear depth 0.0: a larger stored
    // depth wins, so smaller world z (foreground, e.g. 2048 pieces at
    // z = 0.0) must map to a larger depth than larger world z
    // (background, e.g. the board at z = 0.5).
    let (width, height) = (500.0f32, 800.0f32);

    let foreground_depth = ndc_z(0.0, width, height);
    let background_depth = ndc_z(0.5, width, height);
    let backmost_depth = ndc_z(1.0, width, height);

    assert!(foreground_depth > background_depth);
    assert!(background_depth > backmost_depth);
}

fn v2(x: f32, y: f32) -> nalgebra::Vector2<f32> {
    nalgebra::Vector2::new(x, y)
}

fn v4(a: f32, b: f32, c: f32, d: f32) -> nalgebra::Vector4<f32> {
    nalgebra::Vector4::new(a, b, c, d)
}

fn rect(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> ClipRect {
    ClipRect {
        min: v2(min_x, min_y),
        max: v2(max_x, max_y),
    }
}

/// The bounds of an item with no clip.
fn no_clip() -> nalgebra::Vector4<f32> {
    v4(f32::MIN, f32::MIN, f32::MAX, f32::MAX)
}

/// The canonical empty value.
fn empty() -> nalgebra::Vector4<f32> {
    nalgebra::Vector4::zeros()
}

/// The 500x800 design pillarboxed on a 1920x1080 target: 675x1080 at x = 622.
const PILLARBOX: (i32, i32, u32, u32) = (622, 0, 675, 1080);

#[test]
fn clip_bounds_of_none_is_the_largest_finite_rectangle() {
    assert_eq!(clip_bounds(None), no_clip());
}

#[test]
fn clip_bounds_of_a_rectangle_is_its_fields_unchanged() {
    assert_eq!(
        clip_bounds(Some(rect(10.5, -3.25, 200.0, 0.1))),
        v4(10.5, -3.25, 200.0, 0.1)
    );
}

#[test]
fn clip_bounds_of_a_non_finite_field_is_the_canonical_empty_value() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for field in 0..4 {
            let mut c = [0.0, 0.0, 100.0, 100.0];
            c[field] = bad;
            let clip = rect(c[0], c[1], c[2], c[3]);
            assert_eq!(clip_bounds(Some(clip)), empty(), "{clip:?}");
        }
    }
}

#[test]
fn clip_bounds_of_an_empty_rectangle_is_the_canonical_empty_value() {
    for clip in [
        rect(10.0, 0.0, 10.0, 100.0), // zero width
        rect(0.0, 10.0, 100.0, 10.0), // zero height
        rect(10.0, 0.0, 5.0, 100.0),  // max < min on x
        rect(0.0, 10.0, 100.0, 5.0),  // max < min on y
    ] {
        assert_eq!(clip_bounds(Some(clip)), empty(), "{clip:?}");
    }
}

#[test]
fn clip_bounds_to_window_is_the_identity_without_letterboxing() {
    // Exact on whole and half pixels, where the product is exact. Those include every pixel
    // centre, where the half-open rule and not a rounding error must decide the pixel.
    for bounds in [
        v4(0.0, 0.0, 500.0, 800.0),
        v4(10.5, 20.5, 499.5, 799.5),
        v4(-7.0, 3.0, 123.0, 456.0),
    ] {
        assert_eq!(
            clip_bounds_to_window(bounds, (0, 0, 500, 800), 500.0, 800.0),
            bounds
        );
    }
    // Elsewhere `x * 800 / 800` may round the product and land one ulp away from `x`.
    let bounds = v4(0.1, 1.0 / 3.0, 123.456, 799.999);
    let w = clip_bounds_to_window(bounds, (0, 0, 500, 800), 500.0, 800.0);
    for (got, want) in w.iter().zip(bounds.iter()) {
        assert!(
            (got - want).abs() <= want.abs() * f32::EPSILON,
            "{got} vs {want}"
        );
    }
}

#[test]
fn clip_bounds_to_window_maps_the_design_corners_onto_the_pillarbox() {
    assert_eq!(
        clip_bounds_to_window(v4(0.0, 0.0, 500.0, 800.0), PILLARBOX, 500.0, 800.0),
        v4(622.0, 0.0, 1297.0, 1080.0)
    );
}

#[test]
fn clip_bounds_to_window_round_trips_through_window_to_design() {
    use crate::vulkan::sprite_database::window_to_design;

    let target = ext(1920, 1080);
    assert_eq!(letterbox(500.0, 800.0, target), PILLARBOX);
    for (x, y) in [(0.0, 0.0), (10.0, 20.0), (123.25, 456.5), (500.0, 800.0)] {
        let w = clip_bounds_to_window(v4(x, y, x, y), PILLARBOX, 500.0, 800.0);
        let back = window_to_design(500.0, 800.0, target, w.x as f64, w.y as f64);
        assert!(
            (back.x - x).abs() < 1e-3 && (back.y - y).abs() < 1e-3,
            "({x}, {y}) -> ({}, {}) -> {back:?}",
            w.x,
            w.y
        );
    }
}

#[test]
fn clip_bounds_to_window_puts_an_edge_on_a_pixel_centre_exactly() {
    // 10 * 675 / 500 + 622 = 635.5: the centre of window pixel 635, with no rounding error.
    let w = clip_bounds_to_window(v4(10.0, 0.0, 10.0, 0.0), PILLARBOX, 500.0, 800.0);
    assert_eq!(w.x, 635.5);
    assert_eq!(w.z, 635.5);
}

#[test]
fn clip_bounds_to_window_keeps_the_largest_finite_bounds_finite() {
    // A scale above one would overflow f32::MAX to infinity without the clamp.
    let w = clip_bounds_to_window(no_clip(), PILLARBOX, 500.0, 800.0);
    assert_eq!(w, no_clip());
    // A rectangle that bounds one axis and leaves the other unbounded stays valid.
    let w = clip_bounds_to_window(v4(10.0, f32::MIN, 20.0, f32::MAX), PILLARBOX, 500.0, 800.0);
    assert_eq!(w, v4(635.5, f32::MIN, 649.0, f32::MAX));
}

#[test]
fn clip_bounds_to_window_keeps_the_canonical_empty_value_empty() {
    let w = clip_bounds_to_window(empty(), PILLARBOX, 500.0, 800.0);
    assert!(w.x >= w.z && w.y >= w.w, "{w:?}");
    assert!(quad_outside_clip(v2(0.0, 0.0), v2(2000.0, 2000.0), w));
}

#[test]
fn quad_outside_clip_keeps_a_quad_inside_or_straddling_an_edge() {
    let bounds = v4(100.0, 100.0, 200.0, 200.0);
    assert!(!quad_outside_clip(v2(120.0, 120.0), v2(10.0, 10.0), bounds));
    // Straddling each edge.
    assert!(!quad_outside_clip(v2(90.0, 150.0), v2(20.0, 10.0), bounds));
    assert!(!quad_outside_clip(v2(190.0, 150.0), v2(20.0, 10.0), bounds));
    assert!(!quad_outside_clip(v2(150.0, 90.0), v2(10.0, 20.0), bounds));
    assert!(!quad_outside_clip(v2(150.0, 190.0), v2(10.0, 20.0), bounds));
    // Larger than the clip on both axes.
    assert!(!quad_outside_clip(v2(0.0, 0.0), v2(500.0, 500.0), bounds));
}

#[test]
fn quad_outside_clip_rejects_a_quad_that_only_touches_an_edge_from_outside() {
    let bounds = v4(100.0, 100.0, 200.0, 200.0);
    assert!(quad_outside_clip(v2(90.0, 150.0), v2(10.0, 10.0), bounds)); // left
    assert!(quad_outside_clip(v2(200.0, 150.0), v2(10.0, 10.0), bounds)); // right
    assert!(quad_outside_clip(v2(150.0, 90.0), v2(10.0, 10.0), bounds)); // top
    assert!(quad_outside_clip(v2(150.0, 200.0), v2(10.0, 10.0), bounds)); // bottom
}

#[test]
fn quad_outside_clip_rejects_a_quad_wholly_outside_on_each_side() {
    let bounds = v4(100.0, 100.0, 200.0, 200.0);
    assert!(quad_outside_clip(v2(10.0, 150.0), v2(10.0, 10.0), bounds)); // left
    assert!(quad_outside_clip(v2(300.0, 150.0), v2(10.0, 10.0), bounds)); // right
    assert!(quad_outside_clip(v2(150.0, 10.0), v2(10.0, 10.0), bounds)); // top
    assert!(quad_outside_clip(v2(150.0, 300.0), v2(10.0, 10.0), bounds)); // bottom
}

#[test]
fn quad_outside_clip_handles_a_negative_scale_on_each_side_of_an_edge() {
    let bounds = v4(100.0, 100.0, 200.0, 200.0);
    // Extends left from x = 110 to x = 90: straddles the left edge.
    assert!(!quad_outside_clip(
        v2(110.0, 150.0),
        v2(-20.0, 10.0),
        bounds
    ));
    // Extends left from x = 100 to x = 80: touches the left edge from outside.
    assert!(quad_outside_clip(v2(100.0, 150.0), v2(-20.0, 10.0), bounds));
    // Extends up from y = 210 to y = 190: straddles the bottom edge.
    assert!(!quad_outside_clip(
        v2(150.0, 210.0),
        v2(10.0, -20.0),
        bounds
    ));
    // Extends up from y = 230 to y = 210: wholly below.
    assert!(quad_outside_clip(v2(150.0, 230.0), v2(10.0, -20.0), bounds));
}

#[test]
fn quad_outside_clip_never_rejects_with_the_bounds_of_none() {
    for (position, scale) in [
        (v2(0.0, 0.0), v2(1.0, 1.0)),
        (v2(-1e30, -1e30), v2(-5.0, 5.0)),
        (v2(1e30, 1e30), v2(1e30, 1e30)),
        (v2(0.0, 0.0), v2(0.0, 0.0)),
    ] {
        assert!(
            !quad_outside_clip(position, scale, no_clip()),
            "{position:?} {scale:?}"
        );
    }
}

#[test]
fn quad_outside_clip_always_rejects_with_the_canonical_empty_value() {
    // Including quads that contain the point (0, 0), which the edge tests alone would keep.
    for (position, scale) in [
        (v2(-10.0, -10.0), v2(20.0, 20.0)),
        (v2(10.0, 10.0), v2(-20.0, -20.0)),
        (v2(0.0, 0.0), v2(1.0, 1.0)),
        (v2(500.0, 500.0), v2(1.0, 1.0)),
    ] {
        assert!(
            quad_outside_clip(position, scale, empty()),
            "{position:?} {scale:?}"
        );
    }
}

#[test]
fn budget_overflow_message_is_none_when_nothing_was_dropped() {
    assert_eq!(
        budget_overflow_message(0, "sprites", "max_sprites", 32),
        None
    );
}

#[test]
fn budget_overflow_message_names_the_count_and_the_key() {
    assert_eq!(
        budget_overflow_message(1, "sprites", "max_sprites", 32).as_deref(),
        Some("dropped 1 sprites this frame: budgets.max_sprites (32) is full")
    );
    assert_eq!(
        budget_overflow_message(4_000_000, "glyphs", "max_glyphs", 4096).as_deref(),
        Some("dropped 4000000 glyphs this frame: budgets.max_glyphs (4096) is full")
    );
}
