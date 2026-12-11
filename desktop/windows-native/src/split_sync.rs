//! Split view, as GTK's: the reader follows the source as it scrolls and the
//! source follows the reader while the reader leads. Positions map through
//! the rendered blocks' anchors (source offset, block), linear between the
//! two anchors around the top of the leading pane, so a tall picture or
//! formula on one side never drags the other out of step. Also which reader
//! layouts survive a re-render after typing.

/// Blocks a re-render left alone, as (new index, old index): the unchanged
/// `prefix` and `suffix` of the old and new block lists.
pub fn carried(old_len: usize, new_len: usize, prefix: usize, suffix: usize) -> Vec<(usize, usize)> {
    let prefix = prefix.min(old_len).min(new_len);
    let suffix = suffix.min(old_len - prefix).min(new_len - prefix);
    (0..prefix)
        .map(|index| (index, index))
        .chain((0..suffix).map(|back| (new_len - suffix + back, old_len - suffix + back)))
        .collect()
}

/// The anchors (by position in `anchors`) on either side of `key`: the last
/// one at or before it and the first after it. `by_block` keys anchors by
/// their reader block, else by their source offset.
pub fn around(anchors: &[(usize, usize)], key: usize, by_block: bool) -> (Option<usize>, Option<usize>) {
    let after = anchors.partition_point(|(offset, block)| if by_block { *block <= key } else { *offset <= key });
    (after.checked_sub(1), (after < anchors.len()).then_some(after))
}

/// Where the other pane scrolls to: the ends meet the ends, and between them
/// the leading pane's `top` maps linearly through `points` (lead y, other y).
pub fn target(points: &[(f64, f64)], top: f64, at_start: bool, at_end: bool, other_max: f64) -> f64 {
    let other_max = other_max.max(0.0);
    if at_start {
        0.0
    } else if at_end {
        other_max
    } else if points.is_empty() {
        top.clamp(0.0, other_max)
    } else {
        smd_document::editing::interpolate(points, top).clamp(0.0, other_max)
    }
}

/// The source offset a click on reader block `block` puts the caret at: the
/// start of the nearest block at or before it that has one.
pub fn source_of(anchors: &[(usize, usize)], block: usize) -> Option<usize> {
    let (before, after) = around(anchors, block, true);
    before.or(after).map(|at| anchors[at].0)
}

/// What typing changed between two texts, in bytes: the common prefix's end
/// and where the changed part ends in the old and in the new text.
pub fn edit_window(old: &str, new: &str) -> (usize, usize, usize) {
    let mut prefix = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old.bytes().rev().zip(new.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    (prefix, old.len() - suffix, new.len() - suffix)
}

/// Styling to redo after an edit: `old` and `new` are the styled ranges
/// before and after it, `old_dirty` and `new_dirty` the edited stretch in
/// each (starting together). The stretch grows over any range that crosses
/// it; outside it the two must match (the old shifted past the edit), else
/// None: everything is styled again.
pub fn restyle<T: PartialEq>(
    old: &[(std::ops::Range<i32>, T)],
    new: &[(std::ops::Range<i32>, T)],
    old_dirty: std::ops::Range<i32>,
    new_dirty: std::ops::Range<i32>,
) -> Option<std::ops::Range<i32>> {
    let delta = new_dirty.end - old_dirty.end;
    // Old positions in the new text: before the edit unchanged, after it shifted.
    let (mut start, mut end) = (new_dirty.start, new_dirty.end);
    loop {
        let (before, after) = (start, end);
        let old_end = end - delta;
        for (range, _) in old {
            if range.start < old_end && start < range.end {
                start = start.min(range.start);
                end = end.max(if range.end > old_end { range.end + delta } else { end });
            }
        }
        for (range, _) in new {
            if range.start < end && start < range.end {
                start = start.min(range.start);
                end = end.max(range.end);
            }
        }
        if (start, end) == (before, after) {
            break;
        }
    }
    let old_end = end - delta;
    let outside_old = old.iter().filter(|(range, _)| range.end <= start || range.start >= old_end).map(|(range, kind)| {
        let shift = if range.start >= old_end { delta } else { 0 };
        (range.start + shift..range.end + shift, kind)
    });
    let outside_new = new.iter().filter(|(range, _)| range.end <= start || range.start >= end).map(|(range, kind)| (range.clone(), kind));
    outside_old.eq(outside_new).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carried_blocks_skip_the_edited_middle() {
        // 5 blocks became 6: the first two and the last two are the same.
        assert_eq!(carried(5, 6, 2, 2), [(0, 0), (1, 1), (4, 3), (5, 4)]);
        // An unchanged note keeps everything once (prefix covers it all).
        assert_eq!(carried(3, 3, 3, 3), [(0, 0), (1, 1), (2, 2)]);
        assert_eq!(carried(0, 4, 0, 0), []);
        // A block removed from the end.
        assert_eq!(carried(4, 3, 3, 0), [(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn anchors_around_a_position() {
        let anchors = [(0, 0), (10, 2), (30, 5)];
        assert_eq!(around(&anchors, 12, false), (Some(1), Some(2)));
        assert_eq!(around(&anchors, 30, false), (Some(2), None));
        assert_eq!(around(&anchors, 3, true), (Some(1), Some(2)));
        assert_eq!(around(&[(4, 1)], 0, true), (None, Some(0)));
    }

    #[test]
    fn scroll_maps_linearly_between_anchors_and_pins_the_ends() {
        let points = [(100.0, 400.0), (200.0, 600.0)];
        assert_eq!(target(&points, 150.0, false, false, 2000.0), 500.0);
        assert_eq!(target(&points, 150.0, true, false, 2000.0), 0.0);
        assert_eq!(target(&points, 150.0, false, true, 2000.0), 2000.0);
        // Past the last anchor the other pane moves one for one.
        assert_eq!(target(&points[..1], 130.0, false, false, 2000.0), 430.0);
        assert_eq!(target(&points, 199.0, false, false, 450.0), 450.0);
    }

    #[test]
    fn a_click_goes_to_its_blocks_source() {
        let anchors = [(0, 0), (10, 2), (30, 5)];
        assert_eq!(source_of(&anchors, 2), Some(10));
        assert_eq!(source_of(&anchors, 4), Some(10));
        assert_eq!(source_of(&anchors, 9), Some(30));
        assert_eq!(source_of(&[(7, 3)], 1), Some(7));
        assert_eq!(source_of(&[], 1), None);
    }

    #[test]
    fn typing_finds_its_window() {
        assert_eq!(edit_window("hello world", "hello brave world"), (6, 6, 12));
        assert_eq!(edit_window("abc", "abc"), (3, 3, 3));
        assert_eq!(edit_window("aaa", "aaaa"), (3, 3, 4));
        assert_eq!(edit_window("x é y", "x è y"), (2, 4, 4));
    }

    #[test]
    fn restyle_only_the_edited_stretch() {
        // `**a** b` → `**a** bc`: the bold span stays, the edit is at 7.
        let old = [(0..5, 1)];
        let new = [(0..5, 1)];
        assert_eq!(restyle(&old, &new, 7..7, 7..8), Some(7..8));
        // A span after the edit shifts with it.
        let old = [(0..2, 1), (10..12, 2)];
        let new = [(0..2, 1), (11..13, 2)];
        assert_eq!(restyle(&old, &new, 5..5, 5..6), Some(5..6));
        // A span crossing the edit grows the stretch over it.
        let old = [(0..20, 3)];
        let new = [(0..21, 3)];
        assert_eq!(restyle(&old, &new, 5..5, 5..6), Some(0..21));
        // Opening a fence restyles what follows: differs outside, so all.
        let old = [(0..2, 1), (30..32, 2)];
        let new = [(0..2, 1), (5..40, 3)];
        assert_eq!(restyle(&old, &new, 5..5, 5..8), Some(5..40));
        let old = [(0..2, 1), (30..32, 2), (50..52, 2)];
        let new = [(0..2, 1), (5..40, 3), (54..56, 2)];
        assert_eq!(restyle(&old, &new, 5..5, 5..8), None);
    }
}
