/// Number of columns of a square-celled grid that spreads `count` cells over a `width` x `height`
/// area. The last row may extend past `height` by up to one cell.
pub fn grid_columns(count: u32, width: f32, height: f32) -> u32 {
    ((count as f32 * width / height).sqrt().ceil() as u32).max(1)
}

#[cfg(test)]
#[path = "grid_tests.rs"]
mod tests;
