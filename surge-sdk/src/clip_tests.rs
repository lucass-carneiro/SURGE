use super::*;
use nalgebra::Vector2;

fn rect(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> ClipRect {
    ClipRect {
        min: Vector2::new(min_x, min_y),
        max: Vector2::new(max_x, max_y),
    }
}

/// Empty by the half-open rule, and free of NaN: a NaN component would make both comparisons
/// false and fail the assertion instead of passing as empty.
fn assert_empty(r: ClipRect) {
    assert!(
        r.max.x <= r.min.x || r.max.y <= r.min.y,
        "expected an empty rectangle, got {r:?}"
    );
    assert!(r.is_finite(), "expected finite components, got {r:?}");
}

fn assert_empty_both_ways(a: ClipRect, b: ClipRect) {
    assert_empty(a.intersect(&b));
    assert_empty(b.intersect(&a));
}

#[test]
fn overlapping_takes_each_edge_from_its_operand() {
    // Values that are not exactly representable, so `==` checks that no edge was recomputed.
    let a = rect(0.1, 0.7, 10.3, 20.9);
    let b = rect(5.3, 0.2, 30.7, 15.1);

    for r in [a.intersect(&b), b.intersect(&a)] {
        assert_eq!(r.min.x, b.min.x);
        assert_eq!(r.min.y, a.min.y);
        assert_eq!(r.max.x, a.max.x);
        assert_eq!(r.max.y, b.max.y);
    }
}

#[test]
fn nested_gives_the_inner_rectangle() {
    let outer = rect(-3.3, 1.1, 100.7, 200.9);
    let inner = rect(10.1, 20.3, 50.7, 60.9);

    for r in [outer.intersect(&inner), inner.intersect(&outer)] {
        assert_eq!(r.min.x, inner.min.x);
        assert_eq!(r.min.y, inner.min.y);
        assert_eq!(r.max.x, inner.max.x);
        assert_eq!(r.max.y, inner.max.y);
    }
}

#[test]
fn identical_rectangles_intersect_to_themselves() {
    let a = rect(0.1, 0.2, 0.3, 0.4);
    assert_eq!(a.intersect(&a), a);
}

#[test]
fn touching_at_an_edge_is_empty() {
    let left = rect(0.0, 0.0, 10.5, 10.0);
    let right = rect(10.5, 0.0, 20.0, 10.0);
    assert_empty_both_ways(left, right);

    let top = rect(0.0, 0.0, 10.0, 7.25);
    let bottom = rect(0.0, 7.25, 10.0, 20.0);
    assert_empty_both_ways(top, bottom);
}

#[test]
fn disjoint_is_empty() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    assert_empty_both_ways(a, rect(20.0, 0.0, 30.0, 10.0));
    assert_empty_both_ways(a, rect(0.0, 20.0, 10.0, 30.0));
    assert_empty_both_ways(a, rect(20.0, 20.0, 30.0, 30.0));
}

#[test]
fn an_empty_operand_gives_an_empty_result() {
    let a = rect(0.0, 0.0, 100.0, 100.0);
    // Zero width, zero height, and both, all inside `a`.
    assert_empty_both_ways(a, rect(10.0, 10.0, 10.0, 50.0));
    assert_empty_both_ways(a, rect(10.0, 10.0, 50.0, 10.0));
    assert_empty_both_ways(a, rect(10.0, 10.0, 10.0, 10.0));
}

#[test]
fn an_inverted_operand_gives_an_empty_result() {
    let a = rect(0.0, 0.0, 100.0, 100.0);
    assert_empty_both_ways(a, rect(50.0, 10.0, 20.0, 60.0));
    assert_empty_both_ways(a, rect(10.0, 60.0, 50.0, 20.0));
    assert_empty_both_ways(a, rect(50.0, 60.0, 20.0, 20.0));
}

#[test]
fn a_non_finite_component_in_either_operand_gives_an_empty_result() {
    let valid = rect(0.0, 0.0, 100.0, 100.0);
    let wide = rect(-1000.0, -1000.0, 1000.0, 1000.0);

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for field in 0..4 {
            let mut r = valid;
            match field {
                0 => r.min.x = bad,
                1 => r.min.y = bad,
                2 => r.max.x = bad,
                _ => r.max.y = bad,
            }
            // An infinity in the right place would describe a rectangle that `f32::max` and
            // `f32::min` handle without trouble; it must still be rejected. Intersecting with a
            // wider rectangle means a NaN dropped by `max`/`min` would leave a non-empty result.
            assert_empty_both_ways(r, wide);
            assert_empty_both_ways(r, valid);
            assert_empty_both_ways(r, r);
        }
    }
}

#[test]
fn round_trips_through_postcard() {
    let original = rect(12.5, -3.25, 640.1, 480.7);

    let bytes = postcard::to_stdvec(&original).unwrap();
    let decoded: ClipRect = postcard::from_bytes(&bytes).unwrap();

    assert_eq!(decoded, original);
}
