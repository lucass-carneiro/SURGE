use std::fmt;

/// Why the swapchain has to be rebuilt before the next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RebuildReason {
    WindowResized,
    AcquireOutOfDate,
    AcquireSuboptimal,
    PresentOutOfDate,
    PresentSuboptimal,
    ModuleReload,
}

impl fmt::Display for RebuildReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WindowResized => "window resized",
            Self::AcquireOutOfDate => "acquire out of date",
            Self::AcquireSuboptimal => "acquire suboptimal",
            Self::PresentOutOfDate => "present out of date",
            Self::PresentSuboptimal => "present suboptimal",
            Self::ModuleReload => "module reload",
        })
    }
}

/// The swapchain rebuild waiting for the next frame, with every reason it was asked for.
#[derive(Default)]
pub(crate) struct PendingRebuild {
    reasons: Vec<RebuildReason>,
}

impl PendingRebuild {
    pub(crate) fn request(&mut self, reason: RebuildReason) {
        if !self.reasons.contains(&reason) {
            self.reasons.push(reason);
        }
    }

    pub(crate) fn is_pending(&self) -> bool {
        !self.reasons.is_empty()
    }

    /// Whether the databases must be rebuilt along with the swapchain. A reloaded module starts
    /// from an empty canvas, so it needs one even when the swapchain came back unchanged.
    pub(crate) fn needs_new_canvas(&self, swapchain_changed: bool) -> bool {
        swapchain_changed || self.reasons.contains(&RebuildReason::ModuleReload)
    }

    pub(crate) fn clear(&mut self) {
        self.reasons.clear();
    }
}

impl fmt::Display for PendingRebuild {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, reason) in self.reasons.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{reason}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "rebuild_tests.rs"]
mod tests;
