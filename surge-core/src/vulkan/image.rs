use super::{AllocatedImage, DEPTH_FORMAT, SwapchainData};
use crate::errors::VulkanError;
use ash::{self, khr, vk};
use vk_mem::Alloc;

/// Inputs for [`create_swapchain`].
///
/// `window_size` is the window's size in physical pixels. It is only a request: the surface's own
/// extent wins when it reports one.
/// `old_swapchain` is [`vk::SwapchainKHR::null`] on first creation and the retiring swapchain on a
/// recreate.
pub(super) struct SwapchainParams<'a> {
    pub instance: &'a ash::Instance,
    pub physical_device: vk::PhysicalDevice,
    pub device: &'a ash::Device,
    pub surface_loader: &'a khr::surface::Instance,
    pub surface: vk::SurfaceKHR,
    pub window_size: vk::Extent2D,
    pub vsync: bool,
    pub old_swapchain: vk::SwapchainKHR,
}

pub(super) fn create_swapchain(params: SwapchainParams) -> Result<SwapchainData, VulkanError> {
    let SwapchainParams {
        instance,
        physical_device,
        device,
        surface_loader,
        surface,
        window_size,
        vsync,
        old_swapchain,
    } = params;

    let surface_capabilities = unsafe {
        surface_loader
            .get_physical_device_surface_capabilities(physical_device, surface)
            .map_err(VulkanError::SurfaceCapabilityQueryError)?
    };

    let extent = swapchain_extent(&surface_capabilities, window_size);
    log::info!("Creating {}x{} swapchain", extent.width, extent.height);

    let surface_formats = unsafe {
        surface_loader
            .get_physical_device_surface_formats(physical_device, surface)
            .map_err(VulkanError::SurfaceFormatQueryError)?
    };

    // Device selection guarantees at least one format. The renderer's colour pipeline is linear:
    // textures are sampled through `_SRGB` views (decoded to linear), blending happens in linear
    // space, and an `_SRGB` swapchain encodes on write. So an sRGB format is required for correct
    // colours; UNORM is only a degraded fallback.
    let surface_format = [vk::Format::B8G8R8A8_SRGB, vk::Format::R8G8B8A8_SRGB]
        .into_iter()
        .find_map(|wanted| {
            surface_formats.iter().copied().find(|f| {
                f.format == wanted && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            })
        })
        .unwrap_or_else(|| {
            log::warn!(
                "Surface offers no sRGB format, falling back to {:?}/{:?}; colours will be too dark",
                surface_formats[0].format,
                surface_formats[0].color_space
            );
            surface_formats[0]
        });
    let format = surface_format.format;
    let color_space = surface_format.color_space;

    let image_count = if surface_capabilities.max_image_count > 0 {
        surface_capabilities
            .max_image_count
            .min(surface_capabilities.min_image_count + 1)
    } else {
        surface_capabilities.min_image_count + 1
    };

    let present_modes = unsafe {
        surface_loader
            .get_physical_device_surface_present_modes(physical_device, surface)
            .map_err(VulkanError::SurfacePresentModeQueryError)?
    };

    // FIFO is the only mode the spec guarantees.
    let present_mode = if !vsync && present_modes.contains(&vk::PresentModeKHR::IMMEDIATE) {
        vk::PresentModeKHR::IMMEDIATE
    } else {
        if !vsync {
            log::warn!("IMMEDIATE present mode unavailable, falling back to FIFO");
        }
        vk::PresentModeKHR::FIFO
    };

    let swapchain_create_info = vk::SwapchainCreateInfoKHR::default()
        .surface(surface)
        .min_image_count(image_count)
        .image_format(format)
        .image_color_space(color_space)
        .image_extent(extent)
        .image_array_layers(1)
        // Swapchain images are only ever rendered to; COLOR_ATTACHMENT is the one usage the spec
        // requires every surface to support, so there is nothing to check against
        // `supported_usage_flags`.
        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(surface_capabilities.current_transform)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(present_mode)
        .clipped(true)
        .old_swapchain(old_swapchain);

    let swapchain_loader = khr::swapchain::Device::new(instance, device);
    let swapchain = unsafe {
        swapchain_loader
            .create_swapchain(&swapchain_create_info, None)
            .map_err(VulkanError::SwapchainCreationError)?
    };

    let images = unsafe {
        swapchain_loader
            .get_swapchain_images(swapchain)
            .map_err(VulkanError::SwapchainCreationError)?
    };

    let mut image_views = Vec::new();

    for image in &images {
        let sr = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };

        let ivci = vk::ImageViewCreateInfo {
            view_type: vk::ImageViewType::TYPE_2D,
            format,
            subresource_range: sr,
            image: *image,
            ..Default::default()
        };

        image_views.push(unsafe {
            device
                .create_image_view(&ivci, None)
                .map_err(VulkanError::ImageViewCreationError)
        }?);
    }

    Ok(SwapchainData {
        swapchain_loader,
        swapchain,
        images,
        image_views,
        format,
        extent,
    })
}

/// The extent a swapchain on a surface with `capabilities` must have, for a window of
/// `window_size` physical pixels.
///
/// A `current_extent` of `u32::MAX` is the spec's "the surface size is up to you" sentinel, which
/// Wayland always reports: the swapchain then takes the window's size, held to the allowed range.
/// Anything else is the size the surface already has, and the only one that is valid.
pub(super) fn swapchain_extent(
    capabilities: &vk::SurfaceCapabilitiesKHR,
    window_size: vk::Extent2D,
) -> vk::Extent2D {
    if capabilities.current_extent.width != u32::MAX {
        return capabilities.current_extent;
    }

    // `max` then `min` instead of `clamp`, which panics on a surface that reports min > max.
    let fit = |size: u32, min: u32, max: u32| size.max(min).min(max).max(1);
    vk::Extent2D {
        width: fit(
            window_size.width,
            capabilities.min_image_extent.width,
            capabilities.max_image_extent.width,
        ),
        height: fit(
            window_size.height,
            capabilities.min_image_extent.height,
            capabilities.max_image_extent.height,
        ),
    }
}

pub(super) fn create_depth_image(
    memory_allocator: &vk_mem::Allocator,
    device: &ash::Device,
    swapchain_extent: vk::Extent2D,
) -> Result<AllocatedImage, VulkanError> {
    // Must match the swapchain (and so the render area), not the configured design resolution:
    // in borderless fullscreen the surface is the monitor size.
    let extent = vk::Extent3D {
        width: swapchain_extent.width,
        height: swapchain_extent.height,
        depth: 1,
    };

    let image_ci = vk::ImageCreateInfo {
        image_type: vk::ImageType::TYPE_2D,
        format: DEPTH_FORMAT,
        extent,
        mip_levels: 1,
        array_layers: 1,
        samples: vk::SampleCountFlags::TYPE_1,
        tiling: vk::ImageTiling::OPTIMAL,
        usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        ..Default::default()
    };

    let alloc_ci = vk_mem::AllocationCreateInfo {
        usage: vk_mem::MemoryUsage::AutoPreferDevice,
        ..Default::default()
    };

    let (depth_image, depth_image_allocation) = unsafe {
        memory_allocator
            .create_image(&image_ci, &alloc_ci)
            .map_err(VulkanError::DepthImageCreationError)
    }?;

    let sr = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::DEPTH,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };

    let ivci = vk::ImageViewCreateInfo {
        view_type: vk::ImageViewType::TYPE_2D,
        format: DEPTH_FORMAT,
        subresource_range: sr,
        image: depth_image,
        ..Default::default()
    };

    let depth_image_view = unsafe {
        device
            .create_image_view(&ivci, None)
            .map_err(VulkanError::ImageViewCreationError)
    }?;

    Ok(AllocatedImage {
        image: depth_image,
        image_view: depth_image_view,
        image_memory: depth_image_allocation,
    })
}

/// Whether writing to an attachment of `format` applies the sRGB transfer function.
pub(super) fn is_srgb_format(format: vk::Format) -> bool {
    matches!(
        format,
        vk::Format::B8G8R8A8_SRGB | vk::Format::R8G8B8A8_SRGB
    )
}

/// The sRGB electro-optical transfer function: an encoded value in `[0, 1]` to linear light.
pub(super) fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
