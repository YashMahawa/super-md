//! The bookkeeping behind Live's block widgets (`live_widgets`), kept
//! platform-free and tested: where the blocks are in UTF-16 (AppKit's
//! units), how an edit moves them without parsing the note again, which
//! character ranges must be laid out again when the set of widgets
//! changes, and which blocks to draw first (those on screen).

use std::ops::Range;
use std::rc::Rc;

/// One block Live can show as a widget, in UTF-16 units of the note.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    /// What Read draws for it (quote markers taken off).
    pub markdown: Rc<str>,
    /// An inline formula's TeX.
    pub inline: Option<Rc<str>>,
}

/// Character ranges (as `live_widgets::blocks` gives them) in UTF-16.
pub fn to_utf16(source: &str, blocks: Vec<(Range<usize>, String, Option<String>)>) -> Vec<Block> {
    let mut wanted: Vec<usize> = blocks.iter().flat_map(|(range, ..)| [range.start, range.end]).collect();
    wanted.sort_unstable();
    wanted.dedup();
    let mut units = std::collections::HashMap::with_capacity(wanted.len());
    let (mut chars, mut unit) = (0usize, 0usize);
    let mut next = wanted.iter().peekable();
    let mut iter = source.chars();
    loop {
        while next.peek().is_some_and(|&&at| at == chars) {
            units.insert(chars, unit);
            next.next();
        }
        if next.peek().is_none() {
            break;
        }
        let Some(ch) = iter.next() else { break };
        chars += 1;
        unit += ch.len_utf16();
    }
    blocks
        .into_iter()
        .filter_map(|(range, markdown, inline)| {
            Some(Block { start: *units.get(&range.start)?, end: *units.get(&range.end)?, markdown: markdown.into(), inline: inline.map(Into::into) })
        })
        .collect()
}

/// An edit in UTF-16 units: `start..old_end` became `start..new_end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

impl Edit {
    /// Where a position after the edit moved to.
    pub fn moved(&self, at: usize) -> usize {
        at + self.new_end - self.old_end
    }

    pub fn size(&self) -> usize {
        (self.old_end - self.start).max(self.new_end - self.start)
    }
}

/// The edit that turned `old` into `new` (their common start and end
/// kept), `None` when they are the same.
pub fn edit_between(old: &str, new: &str) -> Option<Edit> {
    if old == new {
        return None;
    }
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let most = a.len().min(b.len()) - prefix;
    let mut suffix = a.iter().rev().zip(b.iter().rev()).take(most).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(a.len() - suffix) || !new.is_char_boundary(b.len() - suffix) {
        suffix -= 1;
    }
    let start = old[..prefix].encode_utf16().count();
    Some(Edit {
        start,
        old_end: start + old[prefix..a.len() - suffix].encode_utf16().count(),
        new_end: start + new[prefix..b.len() - suffix].encode_utf16().count(),
    })
}

/// `blocks` after `edit`: those before it stay, those after it move, and
/// any the edit touches (or borders) go until the note is parsed again.
pub fn shift(blocks: &[Block], edit: &Edit) -> Vec<Block> {
    blocks
        .iter()
        .filter_map(|block| {
            if block.end < edit.start {
                Some(block.clone())
            } else if block.start > edit.old_end {
                Some(Block { start: edit.moved(block.start), end: edit.moved(block.end), ..block.clone() })
            } else {
                None
            }
        })
        .collect()
}

/// A widget on screen: its range and height (a different height is a
/// different widget to the layout).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub start: usize,
    pub end: usize,
    pub height: f64,
}

/// Placed widgets after `edit`: as `shift`, and the ranges of any it
/// dropped (their characters show again).
pub fn shift_placed(placed: &[Placed], edit: &Edit) -> (Vec<Placed>, Vec<Range<usize>>) {
    let mut kept = Vec::with_capacity(placed.len());
    let mut dropped = Vec::new();
    for widget in placed {
        if widget.end < edit.start {
            kept.push(*widget);
        } else if widget.start > edit.old_end {
            kept.push(Placed { start: edit.moved(widget.start), end: edit.moved(widget.end), ..*widget });
        } else {
            dropped.push(widget.start.min(edit.start)..edit.moved(widget.end.max(edit.old_end)));
        }
    }
    (kept, dropped)
}

/// The ranges to lay out again going from widgets `old` to `new` (both
/// sorted, in the same text): each widget that came, went or changed size.
pub fn changed(old: &[Placed], new: &[Placed]) -> Vec<Range<usize>> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < old.len() || j < new.len() {
        match (old.get(i), new.get(j)) {
            (Some(a), Some(b)) if a == b => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) if a.start == b.start => {
                out.push(a.start..a.end.max(b.end));
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) if a.start < b.start => {
                out.push(a.start..a.end);
                i += 1;
            }
            (Some(_), Some(b)) => {
                out.push(b.start..b.end);
                j += 1;
            }
            (Some(a), None) => {
                out.push(a.start..a.end);
                i += 1;
            }
            (None, Some(b)) => {
                out.push(b.start..b.end);
                j += 1;
            }
            (None, None) => break,
        }
    }
    merge(out)
}

/// Overlapping or touching ranges joined, in order.
pub fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// Block indexes in drawing order: those meeting `visible` first, then
/// the others by their distance from it.
pub fn by_distance(blocks: &[Block], visible: &Range<usize>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by_key(|&index| {
        let block = &blocks[index];
        if block.end >= visible.start && block.start <= visible.end {
            0
        } else if block.start > visible.end {
            block.start - visible.end
        } else {
            visible.start - block.end
        }
    });
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(start: usize, end: usize, markdown: &str) -> Block {
        Block { start, end, markdown: markdown.into(), inline: None }
    }

    #[test]
    fn character_ranges_become_utf16_units() {
        let source = "é𝑥 $a$ b";
        // Characters: é 𝑥 ' ' $ a $ ...; 𝑥 is two UTF-16 units.
        let blocks = to_utf16(source, vec![(3..6, "$a$".into(), Some("a".into()))]);
        assert_eq!(blocks, vec![Block { start: 4, end: 7, markdown: "$a$".into(), inline: Some("a".into()) }]);
    }

    #[test]
    fn an_edit_is_found_between_the_common_ends() {
        assert_eq!(edit_between("abc", "abc"), None);
        assert_eq!(edit_between("abc", "abXc"), Some(Edit { start: 2, old_end: 2, new_end: 3 }));
        assert_eq!(edit_between("aXXc", "ac"), Some(Edit { start: 1, old_end: 3, new_end: 1 }));
        // Repeated letters: the edit is placed after the common start.
        assert_eq!(edit_between("aa", "aaa"), Some(Edit { start: 2, old_end: 2, new_end: 3 }));
        // UTF-16 units, and never inside a character.
        assert_eq!(edit_between("𝑥é", "𝑥è"), Some(Edit { start: 2, old_end: 3, new_end: 3 }));
    }

    #[test]
    fn typing_moves_later_blocks_and_drops_touched_ones() {
        let blocks = vec![block(0, 3, "$a$"), block(10, 13, "$b$"), block(20, 23, "$c$")];
        let edit = Edit { start: 11, old_end: 11, new_end: 12 };
        assert_eq!(shift(&blocks, &edit), vec![block(0, 3, "$a$"), block(21, 24, "$c$")]);
        let before = Edit { start: 5, old_end: 6, new_end: 5 };
        assert_eq!(shift(&blocks, &before), vec![block(0, 3, "$a$"), block(9, 12, "$b$"), block(19, 22, "$c$")]);
    }

    #[test]
    fn placed_widgets_move_with_an_edit_and_dropped_ones_are_redrawn() {
        let placed = [Placed { start: 0, end: 3, height: 10.0 }, Placed { start: 10, end: 13, height: 20.0 }];
        let (kept, dropped) = shift_placed(&placed, &Edit { start: 5, old_end: 5, new_end: 7 });
        assert_eq!(kept[1], Placed { start: 12, end: 15, height: 20.0 });
        assert!(dropped.is_empty());
        let (kept, dropped) = shift_placed(&placed, &Edit { start: 11, old_end: 12, new_end: 11 });
        assert_eq!(kept.len(), 1);
        assert_eq!(dropped, vec![10..12]);
    }

    #[test]
    fn only_widgets_that_changed_are_laid_out_again() {
        let a = Placed { start: 0, end: 3, height: 10.0 };
        let b = Placed { start: 10, end: 13, height: 20.0 };
        let c = Placed { start: 30, end: 40, height: 5.0 };
        assert!(changed(&[a, b, c], &[a, b, c]).is_empty());
        // The caret entered b: only b.
        assert_eq!(changed(&[a, b, c], &[a, c]), vec![10..13]);
        // c drawn taller at a new width, and a new one.
        let taller = Placed { height: 9.0, ..c };
        let d = Placed { start: 50, end: 55, height: 1.0 };
        assert_eq!(changed(&[a, b, c], &[a, b, taller, d]), vec![30..40, 50..55]);
    }

    #[test]
    fn ranges_merge_when_they_meet() {
        assert_eq!(merge(vec![5..8, 0..2, 2..3, 7..9]), vec![0..3, 5..9]);
    }

    #[test]
    fn blocks_on_screen_are_drawn_first() {
        let blocks = vec![block(0, 3, "a"), block(100, 110, "b"), block(200, 210, "c"), block(500, 510, "d")];
        assert_eq!(by_distance(&blocks, &(190..300)), vec![2, 1, 0, 3]);
    }
}
