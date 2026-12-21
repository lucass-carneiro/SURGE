use super::*;

fn ext(width: u32, height: u32) -> vk::Extent2D {
    vk::Extent2D { width, height }
}

/// Capabilities of a surface that lets the application choose the size, as Wayland does.
fn free_size_capabilities(min: vk::Extent2D, max: vk::Extent2D) -> vk::SurfaceCapabilitiesKHR {
    vk::SurfaceCapabilitiesKHR {
        current_extent: ext(u32::MAX, u32::MAX),
        min_image_extent: min,
        max_image_extent: max,
        ..Default::default()
    }
}

#[test]
fn swapchain_extent_follows_a_surface_that_reports_its_size() {
    let capabilities = vk::SurfaceCapabilitiesKHR {
        current_extent: ext(1920, 1080),
        min_image_extent: ext(1920, 1080),
        max_image_extent: ext(1920, 1080),
        ..Default::default()
    };
    assert_eq!(
        swapchain_extent(&capabilities, ext(800, 600)),
        ext(1920, 1080)
    );
}

#[test]
fn swapchain_extent_takes_the_window_size_when_the_surface_has_none() {
    let capabilities = free_size_capabilities(ext(1, 1), ext(16384, 16384));
    assert_eq!(
        swapchain_extent(&capabilities, ext(2560, 1600)),
        ext(2560, 1600)
    );
}

#[test]
fn swapchain_extent_holds_the_window_size_to_the_allowed_range() {
    let capabilities = free_size_capabilities(ext(64, 64), ext(4096, 2048));
    assert_eq!(
        swapchain_extent(&capabilities, ext(8000, 16)),
        ext(4096, 64)
    );
}

#[test]
fn swapchain_extent_is_never_zero() {
    let capabilities = free_size_capabilities(ext(0, 0), ext(16384, 16384));
    assert_eq!(swapchain_extent(&capabilities, ext(0, 0)), ext(1, 1));
}

#[test]
fn swapchain_extent_does_not_panic_when_min_exceeds_max() {
    let capabilities = free_size_capabilities(ext(100, 100), ext(50, 50));
    assert_eq!(swapchain_extent(&capabilities, ext(75, 75)), ext(50, 50));
}

#[test]
fn srgb_to_linear_matches_reference_points() {
    assert_eq!(srgb_to_linear(0.0), 0.0);
    assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
    // Mid-grey 0.5 encoded is ~0.2140 linear.
    assert!((srgb_to_linear(0.5) - 0.2140).abs() < 1e-3);
    // Linear segment.
    assert!((srgb_to_linear(0.04) - 0.04 / 12.92).abs() < 1e-7);
}
