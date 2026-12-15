use super::*;

fn is_half_pixel(v: f32) -> bool {
    v.fract() == 0.5
}

#[test]
fn clip_edges_are_on_half_pixels() {
    for rect in [TEXT_CLIP, FACE_CLIP] {
        for v in [rect.min.x, rect.min.y, rect.max.x, rect.max.y] {
            assert!(is_half_pixel(v), "{v} is not on a half pixel");
        }
    }
}

#[test]
fn lines_that_start_visible_use_only_lowercase_letters_and_spaces() {
    for line in &SCROLL_LINES[..FIRST_HIDDEN_LINE] {
        assert!(
            line.chars().all(|c| c == ' ' || c.is_ascii_lowercase()),
            "{line:?}"
        );
    }
}

#[test]
fn lines_that_start_hidden_share_no_drawn_glyph_with_the_visible_lines() {
    for line in &SCROLL_LINES[FIRST_HIDDEN_LINE..] {
        assert!(line.chars().all(|c| !c.is_ascii_lowercase()), "{line:?}");
    }
}

#[test]
fn hidden_lines_start_wholly_below_the_clip_and_the_line_before_them_inside_it() {
    for index in FIRST_HIDDEN_LINE..SCROLL_LINES.len() {
        let origin = scroll_line_origin(index, 0.0);
        assert!(origin.y >= TEXT_CLIP.max.y, "line {index} at {origin:?}");
    }
    let last_visible = scroll_line_origin(FIRST_HIDDEN_LINE - 1, 0.0);
    assert!(last_visible.y < TEXT_CLIP.max.y, "{last_visible:?}");
}

#[test]
fn scrolling_one_full_cycle_brings_every_line_back() {
    let cycle = SCROLL_PITCH * SCROLL_LINES.len() as f32;
    for index in 0..SCROLL_LINES.len() {
        assert_eq!(
            scroll_line_origin(index, cycle),
            scroll_line_origin(index, 0.0)
        );
    }
}

#[test]
fn scrolled_lines_move_up_and_wrap_into_the_cycle() {
    let top = TEXT_CLIP.min.y - SCROLL_PITCH;
    let bottom = top + SCROLL_PITCH * SCROLL_LINES.len() as f32;
    // Line 1 sits at the top edge at offset zero and moves up with the scroll.
    assert_eq!(scroll_line_origin(1, 0.0).y, TEXT_CLIP.min.y);
    assert_eq!(scroll_line_origin(1, 10.0).y, TEXT_CLIP.min.y - 10.0);
    // Line 0 is at the top of the cycle, so any scroll sends it to the bottom.
    let wrapped = scroll_line_origin(0, 10.0).y;
    assert_eq!(wrapped, bottom - 10.0);
    for scroll in [0.0, 3.25, 100.0, 543.9, 10_000.0] {
        for index in 0..SCROLL_LINES.len() {
            let y = scroll_line_origin(index, scroll).y;
            assert!(top <= y && y < bottom, "line {index} at {y} for {scroll}");
        }
    }
}

#[test]
fn frame_inner_edges_are_the_clip_edges() {
    let t = FRAME_THICKNESS;
    let [top, bottom, left, right] = frame_instances(&TEXT_CLIP, t, 0);

    assert_eq!(top.position.y + top.scale.y, TEXT_CLIP.min.y);
    assert_eq!(bottom.position.y, TEXT_CLIP.max.y);
    assert_eq!(left.position.x + left.scale.x, TEXT_CLIP.min.x);
    assert_eq!(right.position.x, TEXT_CLIP.max.x);

    // The side bars span the rectangle's height exactly, and the top and bottom bars reach over
    // the corners.
    assert_eq!(left.position.y, TEXT_CLIP.min.y);
    assert_eq!(left.position.y + left.scale.y, TEXT_CLIP.max.y);
    assert_eq!(right.position.y, TEXT_CLIP.min.y);
    assert_eq!(right.position.y + right.scale.y, TEXT_CLIP.max.y);
    assert_eq!(top.position.x, TEXT_CLIP.min.x - t);
    assert_eq!(top.position.x + top.scale.x, TEXT_CLIP.max.x + t);
    assert_eq!(bottom.position.x, TEXT_CLIP.min.x - t);
    assert_eq!(bottom.position.x + bottom.scale.x, TEXT_CLIP.max.x + t);

    for bar in [top, bottom, left, right] {
        assert!(bar.clip.is_none());
    }
}

#[test]
fn the_face_is_larger_than_its_clip_on_both_axes() {
    let size = FACE_CLIP.max - FACE_CLIP.min;
    assert!(FACE_SIZE > size.x && FACE_SIZE > size.y);
}
