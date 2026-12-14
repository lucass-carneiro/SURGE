//! Pure, GPU-free helpers shared by every instanced-quad database (`sprite_database`,
//! `font_database`): the orthographic projection and view, the per-instance model matrix, the
//! letterbox mapping from design resolution to the swapchain, the sub-rect UV transform, and the
//! clip-rectangle bounds, their mapping to window pixels and the cull test. They live here so both
//! databases call one copy rather than duplicating the math.

use ash::vk;
use surge_sdk::ClipRect;

/// Creates an orthographic projection for 2D rendering.
/// It places the origin on upper left corner of the game window
/// with +x pointing right, +y pointing down and +z pointing into
/// the screen. Composed with `make_view`'s camera (eye at z = 1,
/// looking at z = 0), a `z` passed to `add_instance` in `[0, 1]`
/// maps to Vulkan NDC/depth `[0, 1]`, with `z = 0` frontmost
/// (depth = 1) and `z = 1` backmost (depth = 0).
///
/// `nalgebra::Matrix4::new_orthographic` emits the GL convention
/// (NDC z in `[-1, 1]`), which Vulkan does not clip-space-remap on
/// its own — Vulkan's NDC/depth range is `[0, 1]` directly. Using
/// the GL matrix as-is silently clips any z whose GL NDC z is
/// negative. This builds the z row for Vulkan's convention directly
/// instead.
///
/// # Parameters:
/// * `width`, `height`: Screen dimensions.
pub fn make_ortho_projection(width: f32, height: f32) -> nalgebra::Matrix4<f32> {
    #[rustfmt::skip]
    let proj = nalgebra::Matrix4::new(
        2.0f32 / width, 0.0,             0.0, -1.0,
        0.0,            2.0f32 / height, 0.0, -1.0,
        0.0,            0.0,            -1.0,  0.0,
        0.0,            0.0,             0.0,  1.0,
    );
    proj
}

/// Creates a view matrix for 2D rendering
///
/// # Parameters:
/// `eye`: Position of the camera in 2D coordinates.
pub fn make_view(eye: nalgebra::Vector2<f32>) -> nalgebra::Matrix4<f32> {
    let eye_3d = nalgebra::Point3::new(eye[0], eye[1], 1.0f32);
    let target = nalgebra::Point3::new(eye[0], eye[1], 0.0f32);
    let up = nalgebra::Vector3::new(0.0f32, 1.0f32, 0.0f32);
    nalgebra::Matrix4::look_at_rh(&eye_3d, &target, &up)
}

/// Create a model matrix for a given quad (a sprite, or a glyph bitmap).
pub fn make_model_matrix(
    position: nalgebra::Vector2<f32>,
    scale: nalgebra::Vector2<f32>,
    z: f32,
) -> nalgebra::Matrix4<f32> {
    let mv = nalgebra::Vector3::new(position[0], position[1], z);
    let sc = nalgebra::Vector3::new(scale[0], scale[1], 1.0f32);
    nalgebra::Matrix4::identity()
        .append_nonuniform_scaling(&sc)
        .append_translation(&mv)
}

/// Converts a sub-rect of a `texture`-sized image (all in texels) into the UV transform
/// `(scale.xy, offset.xy)` the vertex shader applies. Derivation in `extra/subimage.wls`.
/// Returns `None` if the sub-rect is not fully inside the texture; a sub-rect that
/// ends exactly on the texture edge is inside.
pub(crate) fn subtexture_uv_transform(
    origin: [u32; 2],
    extent: [u32; 2],
    texture: [u32; 2],
) -> Option<nalgebra::Vector4<f32>> {
    let fits = |o: u32, e: u32, t: u32| o.checked_add(e).is_some_and(|end| end <= t);

    if !fits(origin[0], extent[0], texture[0]) || !fits(origin[1], extent[1], texture[1]) {
        return None;
    }

    Some(nalgebra::Vector4::new(
        extent[0] as f32 / texture[0] as f32,
        extent[1] as f32 / texture[1] as f32,
        origin[0] as f32 / texture[0] as f32,
        origin[1] as f32 / texture[1] as f32,
    ))
}

/// Largest rectangle with the design resolution's aspect ratio that fits in `target`, centered.
/// Returns `(x, y, width, height)` in target pixels; the leftover bars keep the clear color.
pub(crate) fn letterbox(
    design_w: f32,
    design_h: f32,
    target: vk::Extent2D,
) -> (i32, i32, u32, u32) {
    let scale = (target.width as f32 / design_w).min(target.height as f32 / design_h);
    let width = ((design_w * scale).round() as u32).clamp(1, target.width.max(1));
    let height = ((design_h * scale).round() as u32).clamp(1, target.height.max(1));
    let x = ((target.width - width.min(target.width)) / 2) as i32;
    let y = ((target.height - height.min(target.height)) / 2) as i32;
    (x, y, width, height)
}

/// The design-pixel clip bounds `(min_x, min_y, max_x, max_y)` of an item, from its optional
/// [`ClipRect`]. The cull test ([`quad_outside_clip`]) works on these, and
/// [`clip_bounds_to_window`] maps them to the window pixels the instance record holds.
///
/// - `None` gives the largest finite rectangle, `f32::MIN` to `f32::MAX` on both axes. The bounds
///   end up in a shader operand, and a Vulkan implementation may assume those are never infinite
///   or NaN, so "no clip" is not encoded as an infinity.
/// - A rectangle that is empty (`max <= min` on either axis), or that has a component that is not
///   finite, gives the canonical empty value `(0, 0, 0, 0)`. A bad rectangle then hides its item
///   instead of silently disabling the clip.
/// - Any other rectangle gives its fields unchanged.
#[allow(dead_code)] // Called by the instanced-quad databases once they carry the clip.
pub(crate) fn clip_bounds(clip: Option<ClipRect>) -> nalgebra::Vector4<f32> {
    let Some(clip) = clip else {
        return nalgebra::Vector4::new(f32::MIN, f32::MIN, f32::MAX, f32::MAX);
    };
    let bounds = nalgebra::Vector4::new(clip.min.x, clip.min.y, clip.max.x, clip.max.y);
    // Written as "keep if valid" so that a NaN, which fails every comparison, is rejected.
    let valid = bounds.iter().all(|v| v.is_finite()) && bounds.x < bounds.z && bounds.y < bounds.w;
    if valid {
        bounds
    } else {
        nalgebra::Vector4::zeros()
    }
}

/// Maps design-pixel clip bounds from [`clip_bounds`] to window pixels, the space
/// `gl_FragCoord` is in: origin at the top-left corner of the swapchain image, letterbox bars
/// included. `letterbox` is the `(x, y, width, height)` that [`letterbox`] returns for the
/// design size `design_w` by `design_h`. This is the inverse of `window_to_design`.
///
/// Each coordinate is `design * letterbox_size / design_size + letterbox_offset`, with the product
/// formed before the division and no scale factor precomputed. For a design coordinate on a whole
/// or half pixel the product is exact, so an edge that truly falls on a pixel centre comes out as
/// exactly that centre and the half-open rule, not a rounding error, decides the pixel.
///
/// The result is clamped to `f32::MIN ..= f32::MAX`. A large finite bound times a scale above one
/// would otherwise overflow to infinity; clamping keeps the bounds finite for the shader and keeps
/// a valid rectangle valid. The mapping never reverses the order of two coordinates, so empty
/// bounds stay empty.
#[allow(dead_code)] // Called by the instanced-quad databases once they carry the clip.
pub(crate) fn clip_bounds_to_window(
    bounds: nalgebra::Vector4<f32>,
    letterbox: (i32, i32, u32, u32),
    design_w: f32,
    design_h: f32,
) -> nalgebra::Vector4<f32> {
    let (lx, ly, lw, lh) = letterbox;
    let map = |design: f32, size: u32, design_size: f32, offset: i32| {
        (design * size as f32 / design_size + offset as f32).clamp(f32::MIN, f32::MAX)
    };
    nalgebra::Vector4::new(
        map(bounds.x, lw, design_w, lx),
        map(bounds.y, lh, design_h, ly),
        map(bounds.z, lw, design_w, lx),
        map(bounds.w, lh, design_h, ly),
    )
}

/// Whether a quad at `position` with `scale` (design pixels; a negative scale is legal) lies
/// wholly outside the design-pixel clip `bounds` from [`clip_bounds`], so it can be skipped
/// before its instance record is written.
///
/// It is rejected when the bounds are empty, which includes the canonical empty value, or when on
/// either axis `quad_max <= clip_min` or `quad_min >= clip_max`. This matches the half-open rule
/// of [`ClipRect`]: a quad that only touches the rectangle from outside covers no pixel centre
/// inside it. A quad of which any pixel centre lies inside the bounds is never rejected. With the
/// bounds of `None` a quad is rejected only if it lies wholly at or beyond `f32::MIN` or
/// `f32::MAX`, which is never on screen.
#[allow(dead_code)] // Called by the instanced-quad databases once they carry the clip.
pub(crate) fn quad_outside_clip(
    position: nalgebra::Vector2<f32>,
    scale: nalgebra::Vector2<f32>,
    bounds: nalgebra::Vector4<f32>,
) -> bool {
    // `clip_bounds` never returns NaN, but "keep if non-empty" also treats one as empty.
    let empty = !(bounds.x < bounds.z && bounds.y < bounds.w);
    let far = position + scale;
    let (min_x, max_x) = (position.x.min(far.x), position.x.max(far.x));
    let (min_y, max_y) = (position.y.min(far.y), position.y.max(far.y));
    empty || max_x <= bounds.x || min_x >= bounds.z || max_y <= bounds.y || min_y >= bounds.w
}

/// The one warning a database logs per frame when its budget turned items away, or `None` when
/// nothing was dropped. `items` names what was dropped and `key` is the budget's config key.
pub(crate) fn budget_overflow_message(
    dropped: u32,
    items: &str,
    key: &str,
    budget: u32,
) -> Option<String> {
    (dropped > 0)
        .then(|| format!("dropped {dropped} {items} this frame: budgets.{key} ({budget}) is full"))
}

#[cfg(test)]
#[path = "render_common_tests.rs"]
mod tests;
