//! The device limits that cap `max_textures`, the length of the sprite material set's
//! sampled-image array. The set is not `UPDATE_AFTER_BIND`, so the plain (non-update-after-bind)
//! limits are the ones that apply.

use crate::errors::VulkanError;
use ash::vk;

/// Fragment-stage resources of the sprite pipeline other than the textures that count against
/// `maxPerStageResources`: the one color attachment. Samplers do not count, and the UBO is bound
/// to the vertex stage only.
const OTHER_FRAGMENT_RESOURCES: u32 = 1;

/// The tightest device limit on `max_textures`, and the name of the limit it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextureLimit {
    pub value: u32,
    pub name: &'static str,
}

pub(crate) fn texture_limit(limits: &vk::PhysicalDeviceLimits) -> TextureLimit {
    [
        TextureLimit {
            value: limits.max_per_stage_descriptor_sampled_images,
            name: "maxPerStageDescriptorSampledImages",
        },
        TextureLimit {
            value: limits.max_descriptor_set_sampled_images,
            name: "maxDescriptorSetSampledImages",
        },
        TextureLimit {
            value: limits
                .max_per_stage_resources
                .saturating_sub(OTHER_FRAGMENT_RESOURCES),
            name: "maxPerStageResources minus the color attachment",
        },
    ]
    .into_iter()
    .min_by_key(|limit| limit.value)
    .unwrap_or_else(|| unreachable!("the array is not empty"))
}

pub(crate) fn check_texture_budget(
    requested: u32,
    limits: &vk::PhysicalDeviceLimits,
) -> Result<(), VulkanError> {
    let limit = texture_limit(limits);
    if requested > limit.value {
        return Err(VulkanError::TextureBudgetExceedsDevice {
            requested,
            limit: limit.value,
            limit_name: limit.name,
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "texture_limits_tests.rs"]
mod tests;
