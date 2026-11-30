use super::grid_columns;

#[test]
fn a_single_cell_rounds_up() {
    assert_eq!(grid_columns(1, 800.0, 600.0), 2);
    assert_eq!(grid_columns(1, 600.0, 800.0), 1);
}

#[test]
fn zero_cells_still_has_a_column() {
    assert_eq!(grid_columns(0, 800.0, 600.0), 1);
}

#[test]
fn square_area_gives_a_square_grid() {
    assert_eq!(grid_columns(100, 500.0, 500.0), 10);
}

#[test]
fn grid_overflows_by_at_most_one_cell() {
    let (width, height) = (800.0, 600.0);
    for count in [7, 4096, 50_000, 100_000] {
        let columns = grid_columns(count, width, height);
        let cell = width / columns as f32;
        let rows = count.div_ceil(columns);
        assert!(rows as f32 * cell <= height + cell, "count {count}");
    }
}
