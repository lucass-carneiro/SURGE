use super::*;

#[test]
fn nothing_is_pending_until_a_rebuild_is_requested() {
    let mut pending = PendingRebuild::default();
    assert!(!pending.is_pending());

    pending.request(RebuildReason::PresentSuboptimal);
    assert!(pending.is_pending());

    pending.clear();
    assert!(!pending.is_pending());
}

#[test]
fn an_unchanged_swapchain_keeps_the_canvas() {
    let mut pending = PendingRebuild::default();
    pending.request(RebuildReason::AcquireSuboptimal);
    pending.request(RebuildReason::PresentSuboptimal);

    assert!(!pending.needs_new_canvas(false));
}

#[test]
fn a_changed_swapchain_needs_a_new_canvas() {
    let mut pending = PendingRebuild::default();
    pending.request(RebuildReason::WindowResized);

    assert!(pending.needs_new_canvas(true));
}

#[test]
fn a_module_reload_needs_a_new_canvas_even_if_the_swapchain_is_unchanged() {
    let mut pending = PendingRebuild::default();
    pending.request(RebuildReason::PresentSuboptimal);
    pending.request(RebuildReason::ModuleReload);

    assert!(pending.needs_new_canvas(false));
}

#[test]
fn clearing_forgets_a_module_reload() {
    let mut pending = PendingRebuild::default();
    pending.request(RebuildReason::ModuleReload);
    pending.clear();
    pending.request(RebuildReason::PresentSuboptimal);

    assert!(!pending.needs_new_canvas(false));
}

#[test]
fn reasons_are_listed_once_each_in_the_order_they_were_requested() {
    let mut pending = PendingRebuild::default();
    pending.request(RebuildReason::WindowResized);
    pending.request(RebuildReason::PresentOutOfDate);
    pending.request(RebuildReason::WindowResized);

    assert_eq!(pending.to_string(), "window resized, present out of date");
}
