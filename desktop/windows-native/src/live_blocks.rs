//! Live mode's rendered blocks, as Typora and Obsidian's Live Preview and
//! GTK's Live: display maths, tables, pictures, diagrams, callouts, step
//! cards and the properties block show as Read draws them until the caret
//! enters their lines, which brings their Markdown back. Pure logic: which
//! lines become which block, when they show their source, how the editor
//! makes room for them, and the clickable task boxes.

use smd_document::{LiveDecoration, LiveElement, LiveSpan, LiveStyle};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Formula,
    Table,
    Diagram,
    Image,
    Steps,
    Callout,
    Properties,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Projected {
    /// Whole lines of the note, in bytes: the first line's start to the end
    /// of the last line, before its newline.
    pub bytes: Range<usize>,
    pub kind: Kind,
    /// What Read renders in its place: those lines without their common
    /// indent (a block inside a list item), newlines as `\n`.
    pub markdown: String,
    /// Bytes taken off the front of each line: 0 when `markdown` keeps the
    /// note's own offsets (a step deck's key is then `bytes.start` + its own).
    pub dedent: usize,
}

impl Projected {
    pub fn lines(&self) -> usize {
        self.markdown.split('\n').count()
    }
}

/// Fenced blocks Read draws as a picture or a deck besides `mermaid`,
/// `svg` and `smd-steps`, which `live_elements` already reports.
const FENCED: [(&str, Kind); 4] = [
    ("smd-chart", Kind::Diagram),
    ("smd-tree", Kind::Diagram),
    ("smd-diagram", Kind::Diagram),
    ("smd-step-grid", Kind::Steps),
];

/// The blocks of `text` Live renders, in order, none sharing a line.
/// `spans` and `decorations` are `live_layout(text, true)`'s.
/// `elements` are `live_elements_html(text)`'s.
pub fn projected_with(
    text: &str,
    elements: &[(Range<i32>, LiveElement)],
    spans: &[LiveSpan],
    decorations: &[LiveDecoration],
) -> Vec<Projected> {
    // (range, kind, must the lines hold nothing else, may text precede it)
    let mut found: Vec<(Range<usize>, Kind, bool)> = Vec::new();
    let mut walker = CharBytes::new(text);
    for (range, element) in elements {
        let (Ok(start), Ok(end)) = (usize::try_from(range.start), usize::try_from(range.end)) else {
            continue;
        };
        let bytes = walker.byte(start)..walker.byte(end);
        let (kind, alone) = match element {
            LiveElement::Formula(formula) if formula.display => (Kind::Formula, true),
            LiveElement::Table(_) => (Kind::Table, true),
            LiveElement::Diagram { .. } => (Kind::Diagram, true),
            // `live_elements` already judged that it fills its line, alone
            // or as a whole link (a YouTube card): the line goes with it.
            LiveElement::Image { display: true, .. } => (Kind::Image, false),
            LiveElement::Steps(_) => (Kind::Steps, true),
            _ => continue,
        };
        found.push((bytes, kind, alone));
    }
    for span in spans {
        match span.style {
            LiveStyle::Code => {
                let first = text[span.bytes.clone()].lines().next().unwrap_or_default().trim_start();
                let info = first.trim_start_matches(['`', '~']);
                if info.len() == first.len() {
                    continue;
                }
                let language = smd_document::fence_language(info.split_whitespace().next().unwrap_or_default());
                if let Some((_, kind)) = FENCED.iter().find(|(name, _)| language.eq_ignore_ascii_case(name)) {
                    found.push((trim_newline(text, span.bytes.clone()), *kind, true));
                }
            }
            LiveStyle::Quote => {
                let callout = decorations
                    .iter()
                    .any(|decoration| matches!(decoration, LiveDecoration::Callout(range, _) if range.start == span.bytes.start));
                if callout {
                    found.push((trim_newline(text, span.bytes.clone()), Kind::Callout, true));
                }
            }
            LiveStyle::Properties => found.push((trim_newline(text, span.bytes.clone()), Kind::Properties, true)),
            _ => {}
        }
    }
    let mut lines: Vec<(Range<usize>, Kind)> = found
        .into_iter()
        .filter(|(range, _, _)| range.start < range.end && range.end <= text.len())
        .filter_map(|(range, kind, alone)| {
            let start = line_start(text, range.start);
            let end = line_end(text, range.end.max(range.start + 1) - 1);
            let before = text[start..range.start].trim_matches([' ', '\t']).is_empty();
            let after = text[range.end.min(end)..end].trim_matches([' ', '\t', '\r']).is_empty();
            (!alone || (before && after)).then_some((start..end, kind))
        })
        .collect();
    // An outer block (a callout) keeps what is inside it.
    lines.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
    let mut blocks: Vec<Projected> = Vec::new();
    for (range, kind) in lines {
        if blocks.last().is_some_and(|last| range.start <= last.bytes.end) {
            continue;
        }
        let (markdown, dedent) = dedented(&text[range.clone()]);
        blocks.push(Projected {
            bytes: range,
            kind,
            markdown,
            dedent,
        });
    }
    blocks
}

/// Whether a block shows its Markdown: the caret's line (start to the next
/// line's start) meets its lines. Both in the editor's UTF-16 offsets.
pub fn revealed(block: &Range<i32>, caret_line: &Range<i32>) -> bool {
    block.start < caret_line.end && caret_line.start <= block.end
}

/// How tall each line of a rendered block is in the editor. The first line
/// holds the rendered block's height; the rest shrink to a hairline. The
/// last line of the note keeps its normal height, so the block's position
/// can still be read from a line of ordinary text below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Reserved,
    Hairline,
    Normal,
}

pub fn plan(lines: usize, at_end: bool) -> Vec<Line> {
    let lines = lines.max(1);
    (0..lines)
        .map(|index| {
            if at_end && lines > 1 && index == lines - 1 {
                Line::Normal
            } else if index == 0 {
                Line::Reserved
            } else {
                Line::Hairline
            }
        })
        .collect()
}

/// The rendered block's top, measured up from `below`: the top of the first
/// normal line after the reserved line and its hairlines.
pub fn top(below: i32, reserved: i32, hairlines: usize, pitch: i32) -> i32 {
    below - reserved - hairlines as i32 * pitch
}

/// A first guess at a block's height in device-independent pixels, until
/// Read has laid it out.
pub fn estimate(kind: Kind, lines: usize, em: f32) -> f32 {
    let lines = lines as f32;
    match kind {
        Kind::Formula => 3.2 * em,
        Kind::Table => lines * 1.9 * em,
        Kind::Diagram | Kind::Steps => 18.0 * em,
        Kind::Image => 14.0 * em,
        Kind::Callout => lines * 1.6 * em + 2.2 * em,
        Kind::Properties => lines * 1.3 * em + 1.4 * em,
    }
    .max(em)
}

/// A task item's box in `line`: the bytes of `[ ]` or `[x]`, and whether it
/// is ticked.
pub fn task_box(line: &str) -> Option<(Range<usize>, bool)> {
    static TASK: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let task = TASK.get_or_init(|| {
        regex::Regex::new(r"^[ \t]*(?:>[ \t]?)*[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+(\[[ xX]\])(?:[ \t]|$)").unwrap()
    });
    let found = task.captures(line)?.get(1)?;
    Some((found.range(), &line[found.start() + 1..found.start() + 2] != " "))
}

/// The box's middle character after a click: a tick or a space.
pub fn toggled(checked: bool) -> &'static str {
    if checked {
        " "
    } else {
        "x"
    }
}

/// The heading an in-note link (`#heading`) points at: its line's byte
/// offset, matched by slug as Read's links are.
pub fn heading_for(text: &str, fragment: &str) -> Option<usize> {
    let slug = |text: &str| {
        text.trim()
            .to_lowercase()
            .chars()
            .filter_map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    Some(c)
                } else if c.is_whitespace() {
                    Some('-')
                } else {
                    None
                }
            })
            .collect::<String>()
    };
    let fragment = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
    let wanted = slug(&fragment);
    let mut at = 0;
    let mut fence: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let trimmed = body.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
        } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(&trimmed[..3]);
        } else if let Some(title) = trimmed.strip_prefix('#') {
            let title = title.trim_start_matches('#');
            if title.is_empty() || title.starts_with([' ', '\t']) {
                if slug(title.trim_end_matches('#')) == wanted {
                    return Some(at);
                }
            }
        }
        at += line.len();
    }
    None
}

/// A UTF-16 offset in `text` as a count of characters, for
/// `smd_document::link_at`.
pub fn characters_before(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (count, ch) in text.chars().enumerate() {
        if units >= utf16 {
            return count;
        }
        units += ch.len_utf16();
    }
    text.chars().count()
}

fn trim_newline(text: &str, range: Range<usize>) -> Range<usize> {
    range.start..range.start + text[range].trim_end_matches(['\r', '\n']).len()
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |index| index + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    let end = text[at..].find('\n').map_or(text.len(), |index| at + index);
    if text[..end].ends_with('\r') {
        end - 1
    } else {
        end
    }
}

fn dedented(lines: &str) -> (String, usize) {
    let indent = lines
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    let markdown = lines
        .split('\n')
        .map(|line| {
            let line = line.trim_end_matches('\r');
            let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
            &line[lead.min(indent)..]
        })
        .collect::<Vec<_>>()
        .join("\n");
    (markdown, indent)
}

/// Character offsets to bytes, walking forward (elements come in order).
pub struct CharBytes<'a> {
    text: &'a str,
    chars: usize,
    byte: usize,
}

impl<'a> CharBytes<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, chars: 0, byte: 0 }
    }

    pub fn byte(&mut self, chars: usize) -> usize {
        if chars < self.chars {
            self.chars = 0;
            self.byte = 0;
        }
        for ch in self.text[self.byte..].chars() {
            if self.chars >= chars {
                break;
            }
            self.byte += ch.len_utf8();
            self.chars += 1;
        }
        self.byte
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smd_document::live_elements_html;

    fn blocks(text: &str) -> Vec<Projected> {
        let (spans, decorations) = smd_document::live_layout(text, true);
        projected_with(text, &live_elements_html(text), &spans, &decorations)
    }

    fn kinds(text: &str) -> Vec<(Kind, &str)> {
        blocks(text)
            .into_iter()
            .map(|block| (block.kind, &text[block.bytes]))
            .collect()
    }

    #[test]
    fn display_blocks_take_whole_lines_and_inline_ones_stay_text() {
        let text = "Intro with $x$ inline.\n\n$$\nE = mc^2\n$$\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![Cat](cat.png)\n\nSee ![tiny](t.png) here.\n";
        assert_eq!(
            kinds(text),
            [
                (Kind::Formula, "$$\nE = mc^2\n$$"),
                (Kind::Table, "| a | b |\n|---|---|\n| 1 | 2 |"),
                (Kind::Image, "![Cat](cat.png)"),
            ]
        );
    }

    #[test]
    fn a_display_formula_inside_a_sentence_is_not_lifted_out_of_it() {
        assert!(kinds("Before $$x^2$$ after.\n").is_empty());
    }

    #[test]
    fn diagrams_charts_and_step_cards_are_rendered_but_code_is_not() {
        let text = "```mermaid\ngraph TD; A-->B\n```\n\n```smd-chart\n{}\n```\n\n```rust\nfn main() {}\n```\n\n```smd-steps\n# Deck\n## One\nFirst.\n## Two\nSecond.\n```\n";
        let found = kinds(text);
        assert_eq!(found[0], (Kind::Diagram, "```mermaid\ngraph TD; A-->B\n```"));
        assert_eq!(found[1], (Kind::Diagram, "```smd-chart\n{}\n```"));
        assert_eq!(found[2].0, Kind::Steps);
        assert!(found[2].1.starts_with("```smd-steps") && found[2].1.ends_with("```"));
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn a_callout_is_one_block_with_what_it_holds() {
        let text = "> [!warning]- Careful\n> Body with $$x$$\n> | a |\n\nAfter.\n> plain quote\n";
        assert_eq!(kinds(text), [(Kind::Callout, "> [!warning]- Careful\n> Body with $$x$$\n> | a |")]);
    }

    #[test]
    fn properties_render_as_reads_card() {
        let text = "---\ntitle: Note\ntags: [a]\n---\n# Heading\n";
        let found = blocks(text);
        assert_eq!(found[0].kind, Kind::Properties);
        assert_eq!(&text[found[0].bytes.clone()], "---\ntitle: Note\ntags: [a]\n---");
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_block_in_a_list_item_loses_its_indent_for_read() {
        let text = "- item\n\n  $$\n  x\n  $$\n";
        let found = blocks(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].markdown, "$$\nx\n$$");
        assert_eq!(found[0].dedent, 2);
        assert_eq!(found[0].lines(), 3);
    }

    #[test]
    fn a_linked_picture_alone_on_its_line_takes_the_line() {
        let text = "[![Video](https://img.youtube.com/vi/x/0.jpg)](https://youtu.be/x)\n";
        let found = kinds(text);
        assert_eq!(found, [(Kind::Image, text.trim_end())]);
    }

    #[test]
    fn crlf_lines_end_before_their_return() {
        let text = "$$\r\nx\r\n$$\r\nnext\r\n";
        let found = blocks(text);
        assert_eq!(&text[found[0].bytes.clone()], "$$\r\nx\r\n$$");
        assert_eq!(found[0].markdown, "$$\nx\n$$");
    }

    #[test]
    fn unicode_before_a_block_keeps_byte_ranges_right() {
        let text = "Ünïcödé 😀 $y$\n\n$$\nz\n$$\n";
        let found = blocks(text);
        assert_eq!(&text[found[0].bytes.clone()], "$$\nz\n$$");
    }

    #[test]
    fn the_caret_line_reveals_a_block_from_its_first_to_its_last_line() {
        let block = 10..20;
        assert!(!revealed(&block, &(0..10)));
        assert!(revealed(&block, &(10..15)));
        assert!(revealed(&block, &(15..21)));
        assert!(revealed(&block, &(20..21)));
        assert!(!revealed(&block, &(21..30)));
    }

    #[test]
    fn the_reserved_line_comes_first_unless_the_note_ends_there() {
        use Line::*;
        assert_eq!(plan(1, false), [Reserved]);
        assert_eq!(plan(3, false), [Reserved, Hairline, Hairline]);
        assert_eq!(plan(3, true), [Reserved, Hairline, Normal]);
        assert_eq!(plan(1, true), [Reserved]);
        assert_eq!(plan(2, true), [Reserved, Normal]);
        assert_eq!(top(500, 120, 2, 1), 378);
    }

    #[test]
    fn task_boxes_toggle_only_on_list_items() {
        assert_eq!(task_box("- [ ] write"), Some((2..5, false)));
        assert_eq!(task_box("  * [x] done"), Some((4..7, true)));
        assert_eq!(task_box("> 1. [X] quoted"), Some((5..8, true)));
        assert_eq!(task_box("- [ ]"), Some((2..5, false)));
        assert_eq!(task_box("[ ] not a list"), None);
        assert_eq!(task_box("- [link](x)"), None);
        assert_eq!(toggled(false), "x");
        assert_eq!(toggled(true), " ");
    }

    #[test]
    fn in_note_links_find_their_heading_outside_code() {
        let text = "```\n# Not here\n```\n## Getting Started\nText\n# Café au lait\n";
        assert_eq!(heading_for(text, "getting-started"), text.find("## Getting"));
        assert_eq!(heading_for(text, "caf%C3%A9-au-lait"), text.find("# Café"));
        assert_eq!(heading_for(text, "not-here"), None);
    }

    #[test]
    fn utf16_offsets_count_characters_for_link_lookup() {
        assert_eq!(characters_before("a😀b", 3), 2);
        assert_eq!(characters_before("abc", 9), 3);
    }

    #[test]
    fn estimates_are_never_smaller_than_a_line() {
        assert!(estimate(Kind::Formula, 1, 18.0) >= 18.0);
        assert!(estimate(Kind::Table, 4, 18.0) > estimate(Kind::Table, 2, 18.0));
    }
}
