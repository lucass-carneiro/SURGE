use super::FrameStats;

#[test]
fn first_window_is_discarded() {
    let mut stats = FrameStats::new(1.0);
    assert_eq!(stats.record(0.5, 10), None);
    assert_eq!(stats.record(0.5, 10), None);
}

#[test]
fn reports_once_per_window_after_warm_up() {
    let mut stats = FrameStats::new(1.0);
    stats.record(1.0, 10);

    assert_eq!(stats.record(0.25, 10), None);
    assert_eq!(stats.record(0.25, 10), None);
    assert_eq!(stats.record(0.25, 10), None);
    assert_eq!(
        stats.record(0.25, 10).as_deref(),
        Some("10 sprites: 4.0 fps, mean 250.00 ms, worst 250.00 ms over 4 frames")
    );
    assert_eq!(stats.record(0.25, 10), None);
}

#[test]
fn worst_is_the_longest_frame_of_the_window() {
    let mut stats = FrameStats::new(1.0);
    stats.record(5.0, 1);

    stats.record(0.5, 1);
    assert_eq!(
        stats.record(0.5, 1).as_deref(),
        Some("1 sprites: 2.0 fps, mean 500.00 ms, worst 500.00 ms over 2 frames")
    );

    stats.record(0.75, 1);
    assert_eq!(
        stats.record(0.25, 1).as_deref(),
        Some("1 sprites: 2.0 fps, mean 500.00 ms, worst 750.00 ms over 2 frames")
    );
}
