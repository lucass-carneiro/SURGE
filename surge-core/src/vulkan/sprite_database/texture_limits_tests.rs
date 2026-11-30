use super::*;

fn limits(
    per_stage_sampled: u32,
    set_sampled: u32,
    per_stage_resources: u32,
) -> vk::PhysicalDeviceLimits {
    vk::PhysicalDeviceLimits {
        max_per_stage_descriptor_sampled_images: per_stage_sampled,
        max_descriptor_set_sampled_images: set_sampled,
        max_per_stage_resources: per_stage_resources,
        ..Default::default()
    }
}

fn assert_exceeds(result: Result<(), VulkanError>, requested: u32, limit: u32, name: &str) {
    match result {
        Err(VulkanError::TextureBudgetExceedsDevice {
            requested: r,
            limit: l,
            limit_name,
        }) => {
            assert_eq!((r, l, limit_name), (requested, limit, name));
        }
        other => panic!("expected TextureBudgetExceedsDevice, got {other:?}"),
    }
}

#[test]
fn a_request_below_the_limit_fits() {
    assert!(check_texture_budget(15, &limits(16, 96, 128)).is_ok());
}

#[test]
fn a_request_at_the_limit_fits() {
    assert!(check_texture_budget(16, &limits(16, 96, 128)).is_ok());
}

#[test]
fn a_request_above_the_limit_fails_and_names_both_numbers() {
    assert_exceeds(
        check_texture_budget(17, &limits(16, 96, 128)),
        17,
        16,
        "maxPerStageDescriptorSampledImages",
    );
}

#[test]
fn the_smaller_sampled_image_limit_binds_in_either_order() {
    assert_exceeds(
        check_texture_budget(65, &limits(64, 1000, 4000)),
        65,
        64,
        "maxPerStageDescriptorSampledImages",
    );
    assert_exceeds(
        check_texture_budget(65, &limits(1000, 64, 4000)),
        65,
        64,
        "maxDescriptorSetSampledImages",
    );
}

#[test]
fn per_stage_resources_leaves_room_for_the_color_attachment() {
    let device = limits(1_000_000, 1_000_000, 128);
    assert!(check_texture_budget(127, &device).is_ok());
    assert_exceeds(
        check_texture_budget(128, &device),
        128,
        127,
        "maxPerStageResources minus the color attachment",
    );
}

#[test]
fn a_zero_per_stage_resources_limit_does_not_underflow() {
    assert_eq!(texture_limit(&limits(16, 16, 0)).value, 0);
}
