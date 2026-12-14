use serde::{Deserialize, Serialize};

/// An axis-aligned clip rectangle in design-resolution pixels.
///
/// The space is the one sprites are placed in and the cursor is reported in: the origin is the
/// top-left corner of the design area and y grows downward.
///
/// The rectangle is half-open: a point `p` is inside when `min <= p < max` on both axes. `min` is
/// the top-left corner and lies inside; `max` is the bottom-right corner and lies outside. Two
/// regions that state a shared edge with the same value therefore never both draw a pixel on it
/// and never leave a gap between them.
///
/// The area of a panel at `position` with `size` is
/// `ClipRect { min: position, max: position + size }`.
///
/// A rectangle with `max <= min` on either axis is empty, and an empty rectangle clips everything:
/// an item that carries one is not drawn at all. A rectangle with a component that is not finite
/// is treated the same way.
///
/// Nested regions are combined by the module with [`ClipRect::intersect`]; the engine keeps no
/// clip stack.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClipRect {
    /// Top-left corner, inside the rectangle.
    pub min: nalgebra::Vector2<f32>,
    /// Bottom-right corner, outside the rectangle.
    pub max: nalgebra::Vector2<f32>,
}

impl ClipRect {
    /// The rectangle covered by both `self` and `other`.
    ///
    /// Each axis takes the larger `min` and the smaller `max`, so every edge of the result is an
    /// edge of one operand, bit for bit. An item clipped by `outer` and one clipped by
    /// `outer.intersect(&inner)` share each edge that `outer` supplies exactly.
    ///
    /// Two rectangles that do not overlap, or that only touch along an edge, give an empty
    /// rectangle, and so does an operand that is already empty. If any component of either operand
    /// is not finite the result is empty too, so a bad rectangle hides its item instead of turning
    /// into a valid clip.
    #[must_use]
    pub fn intersect(&self, other: &ClipRect) -> ClipRect {
        // `f32::max` and `f32::min` return the other operand when one is NaN, which would turn a
        // bad rectangle into a valid one, so non-finite input is rejected before they run.
        if !self.is_finite() || !other.is_finite() {
            return ClipRect::empty();
        }
        ClipRect {
            min: nalgebra::Vector2::new(self.min.x.max(other.min.x), self.min.y.max(other.min.y)),
            max: nalgebra::Vector2::new(self.max.x.min(other.max.x), self.max.y.min(other.max.y)),
        }
    }

    fn is_finite(&self) -> bool {
        self.min.x.is_finite()
            && self.min.y.is_finite()
            && self.max.x.is_finite()
            && self.max.y.is_finite()
    }

    fn empty() -> ClipRect {
        ClipRect {
            min: nalgebra::Vector2::zeros(),
            max: nalgebra::Vector2::zeros(),
        }
    }
}

#[cfg(test)]
#[path = "clip_tests.rs"]
mod tests;
