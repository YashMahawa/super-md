//! Live's inline formulas and pictures, as GTK's Live: `$x^2$` or
//! `![icon](a.png)` inside a sentence shows as Read draws it, in the line,
//! until the caret comes onto that line, which brings its Markdown back.
//!
//! Rich Edit cannot hold a picture without changing the note's text, so the
//! item's own characters keep its room: most are hidden, and a few stay as
//! invisible JetBrains Mono at a size that makes them exactly as wide as the
//! picture. The first of them is raised and the last lowered so the line is
//! as tall as the picture needs; Live then paints the picture over them.
//! Pure logic: which items, how big, and which characters keep the room.

use smd_document::{LiveElement, LiveSpan, LiveStyle, MathSnippet};
use std::ops::Range;

/// What an inline item shows: a formula, or a picture by its target.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Art {
    Formula(MathSnippet),
    Image(String),
}

pub struct Inline {
    /// The item's Markdown in the note, in bytes.
    pub bytes: Range<usize>,
    pub art: Art,
    /// The text size around it, as a share of the body's (a heading's).
    pub scale: f32,
    /// An `<img>`'s own `width` and `height` attributes, in CSS pixels.
    pub sized: (Option<u32>, Option<u32>),
}

/// JetBrains Mono's advance, and its Windows ascent and descent, in em.
pub const ADVANCE: f32 = 0.6;
pub const ASCENT: f32 = 1.02;
pub const DESCENT: f32 = 0.3;

/// Formula pictures come at Read's 18 px body size.
const FORMULA_EM: f32 = 18.0;
/// GTK Live's box for an inline picture, in logical pixels.
const IMAGE_BOX: (f32, f32) = (260.0, 150.0);

/// The inline items of `text` Live renders: formulas and pictures that are
/// not a block of their own and not inside one (`blocks`, in bytes).
/// `elements` are `live_elements_html(text)`'s, `spans` `live_layout`'s.
pub fn inline(
    text: &str,
    elements: &[(Range<i32>, LiveElement)],
    blocks: &[Range<usize>],
    spans: &[LiveSpan],
) -> Vec<Inline> {
    let mut found = Vec::new();
    let mut walker = crate::live_blocks::CharBytes::new(text);
    for (range, element) in elements {
        let (Ok(start), Ok(end)) = (usize::try_from(range.start), usize::try_from(range.end)) else {
            continue;
        };
        let bytes = walker.byte(start)..walker.byte(end);
        if bytes.start >= bytes.end || bytes.end > text.len() {
            continue;
        }
        if blocks.iter().any(|block| block.start <= bytes.end && bytes.start <= block.end) {
            continue;
        }
        let art = match element {
            LiveElement::Formula(formula) => Art::Formula(formula.clone()),
            LiveElement::Image { target, .. } if !target.trim().is_empty() => Art::Image(target.to_string()),
            _ => continue,
        };
        // Never across lines: Live reveals whole lines.
        if text[bytes.clone()].contains('\n') {
            continue;
        }
        let scale = spans
            .iter()
            .filter(|span| span.bytes.start <= bytes.start && bytes.end <= span.bytes.end)
            .find_map(|span| match span.style {
                LiveStyle::Heading(level) => Some(heading_scale(level)),
                _ => None,
            })
            .unwrap_or(1.0);
        let sized = match &art {
            Art::Image(_) => html_size(&text[bytes.clone()]),
            Art::Formula(_) => (None, None),
        };
        found.push(Inline { bytes, art, scale, sized });
    }
    found
}

/// An `<img>` tag's `width` and `height` attributes.
fn html_size(source: &str) -> (Option<u32>, Option<u32>) {
    static SIZE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if !source.starts_with('<') {
        return (None, None);
    }
    let size = SIZE.get_or_init(|| regex::Regex::new(r#"(?i)\s(width|height)\s*=\s*["']?(\d{1,5})"#).unwrap());
    let mut found = (None, None);
    for hit in size.captures_iter(source) {
        let value = hit[2].parse().ok().filter(|value| *value > 0);
        if hit[1].eq_ignore_ascii_case("width") {
            found.0 = found.0.or(value);
        } else {
            found.1 = found.1.or(value);
        }
    }
    found
}

/// A heading's size as a share of the body's, as Live sets them.
pub fn heading_scale(level: u8) -> f32 {
    [2.0, 1.5, 1.17, 1.0, 0.83, 0.67][usize::from(level.saturating_sub(1).min(5))]
}

/// An item's size in logical pixels — width, height and depth below the
/// baseline — from its picture's (`formulas::Picture::dimensions`).
/// `em` is the body size.
pub fn size(art: &Art, picture: [f32; 3], em: f32, scale: f32, sized: (Option<u32>, Option<u32>)) -> [f32; 3] {
    let [width, height, descent] = picture;
    match art {
        Art::Formula(_) => {
            let factor = em / FORMULA_EM * scale;
            [width * factor, height * factor, descent * factor]
        }
        // A picture sits on the baseline, fitted into GTK's box.
        Art::Image(_) => {
            // `<img width height>`: that size at the reading scale, as Read.
            let aspect = width / height.max(1.0);
            let wanted = match sized {
                (Some(w), _) => Some(w as f32),
                (None, Some(h)) => Some(h as f32 * aspect),
                _ => None,
            };
            if let Some(wanted) = wanted {
                let wide = (wanted * em / FORMULA_EM).clamp(8.0, IMAGE_BOX.0);
                return [wide, (wide / aspect).max(1.0), 0.0];
            }
            let fit = 1.0_f32
                .min(IMAGE_BOX.0 / width.max(1.0))
                .min(IMAGE_BOX.1 / height.max(1.0));
            [(width * fit).max(1.0), (height * fit).max(1.0), 0.0]
        }
    }
}

/// The characters that keep an item's room, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    /// The item's characters that stay (in UTF-16 units from its start);
    /// the rest are hidden. The first and last carry the rise and drop.
    pub kept: Vec<usize>,
    /// Their size in logical pixels.
    pub size: f32,
    /// How far the first is raised and the last lowered, in logical pixels.
    pub rise: f32,
    pub drop: f32,
}

/// Plan the room for an item whose Markdown is `source`, drawn `size`
/// (`[width, height, depth]`, logical pixels) in a line of `em` pixels.
/// None when the Markdown has too few plain characters to keep it.
pub fn room(source: &str, size: [f32; 3], em: f32) -> Option<Room> {
    let [width, height, descent] = size;
    // Characters JetBrains Mono draws at its one advance, and where a line
    // can't break (no spaces or hyphens).
    let mut candidates = Vec::new();
    let mut unit = 0;
    for ch in source.chars() {
        if (ch.is_ascii_graphic() && ch != '-') || ('\u{391}'..='\u{3c9}').contains(&ch) {
            candidates.push(unit);
        }
        unit += ch.len_utf16();
    }
    if candidates.len() < 3 || width <= 0.0 {
        return None;
    }
    // About 0.8 em per character: big enough to measure well, small enough
    // not to make the line taller than the picture does.
    let wanted = (width / (ADVANCE * 0.8 * em)).round() as usize;
    let count = wanted.clamp(3, candidates.len());
    let size = width / (ADVANCE * count as f32);
    // Spread over the Markdown, so the room starts at its first character
    // and ends at its last.
    let kept: Vec<usize> = (0..count)
        .map(|index| {
            let at = if count == 1 { 0 } else { index * (candidates.len() - 1) / (count - 1) };
            candidates[at]
        })
        .collect();
    let ascent = height - descent;
    Some(Room {
        kept,
        size,
        rise: (ascent - ASCENT * size).max(0.0),
        drop: (descent - DESCENT * size).max(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(text: &str) -> Vec<(String, &str, f32)> {
        let (spans, decorations) = smd_document::live_layout(text, true);
        let elements = smd_document::live_elements_html(text);
        let blocks: Vec<_> = crate::live_blocks::projected_with(text, &elements, &spans, &decorations)
            .into_iter()
            .map(|block| block.bytes)
            .collect();
        inline(text, &elements, &blocks, &spans)
            .into_iter()
            .map(|item| {
                let art = match &item.art {
                    Art::Formula(formula) => format!("tex:{}", formula.tex),
                    Art::Image(target) => format!("img:{target}"),
                };
                (art, &text[item.bytes], item.scale)
            })
            .collect()
    }

    #[test]
    fn formulas_and_pictures_inside_sentences_render_inline_and_blocks_do_not() {
        let text = "Energy $E=mc^2$ and ![dot](dot.png) here.\n\n$$\nx\n$$\n\n![Big](big.png)\n\n`$not$ code`\n";
        assert_eq!(
            items(text),
            [
                ("tex:E=mc^2".to_owned(), "$E=mc^2$", 1.0),
                ("img:dot.png".to_owned(), "![dot](dot.png)", 1.0),
            ]
        );
    }

    #[test]
    fn a_display_formula_inside_a_sentence_stays_in_its_line() {
        let found = items("Before $$x^2$$ after.\n");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, "$$x^2$$");
    }

    #[test]
    fn items_inside_a_rendered_block_are_left_to_it() {
        let text = "> [!note] Title\n> Body $y$\n\n| $a$ | b |\n|---|---|\n| 1 | 2 |\n";
        assert!(items(text).is_empty());
    }

    #[test]
    fn a_formula_in_a_heading_grows_with_it() {
        let found = items("## Area $\\pi r^2$\n");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].2, 1.5);
    }

    #[test]
    fn html_pictures_inside_text_are_inline_too() {
        let found = items("Logo <img src=\"logo.png\" alt=\"L\"> inline.\n");
        assert_eq!(found, [("img:logo.png".to_owned(), "<img src=\"logo.png\" alt=\"L\">", 1.0)]);
    }

    #[test]
    fn unicode_before_an_item_keeps_its_bytes() {
        let text = "Ünïcödé 😀 $y$ end\n";
        let found = items(text);
        assert_eq!(found[0].1, "$y$");
    }

    #[test]
    fn sizes_follow_the_text_and_pictures_fit_gtks_box() {
        let formula = Art::Formula(MathSnippet { tex: "x".into(), display: false });
        assert_eq!(size(&formula, [18.0, 36.0, 9.0], 18.0, 1.0, (None, None)), [18.0, 36.0, 9.0]);
        assert_eq!(size(&formula, [18.0, 36.0, 9.0], 24.0, 1.5, (None, None)), [36.0, 72.0, 18.0]);
        let image = Art::Image("a.png".into());
        assert_eq!(size(&image, [520.0, 100.0, 0.0], 18.0, 1.0, (None, None)), [260.0, 50.0, 0.0]);
        assert_eq!(size(&image, [100.0, 300.0, 0.0], 18.0, 1.0, (None, None)), [50.0, 150.0, 0.0]);
        assert_eq!(size(&image, [16.0, 16.0, 0.0], 18.0, 1.0, (None, None)), [16.0, 16.0, 0.0]);
        // `<img width=24>` at a 27 px body: 36 px, keeping the aspect.
        assert_eq!(size(&image, [180.0, 90.0, 0.0], 27.0, 1.0, (Some(24), None)), [36.0, 18.0, 0.0]);
        assert_eq!(size(&image, [180.0, 90.0, 0.0], 18.0, 1.0, (None, Some(20))), [40.0, 20.0, 0.0]);
        assert_eq!(html_size("<img src=\"a.png\" WIDTH='24' height=12>"), (Some(24), Some(12)));
        assert_eq!(html_size("![a](b.png)"), (None, None));
    }

    #[test]
    fn the_kept_characters_are_exactly_as_wide_as_the_picture() {
        let em = 18.0;
        let plan = room("$E=mc^2$", [60.0, 16.0, 1.0], em).unwrap();
        let width = plan.kept.len() as f32 * ADVANCE * plan.size;
        assert!((width - 60.0).abs() < 1e-3);
        // First and last characters keep the room's ends.
        assert_eq!(plan.kept[0], 0);
        assert_eq!(*plan.kept.last().unwrap(), 7);
        assert!(plan.kept.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(plan.kept.len() >= 3);
    }

    #[test]
    fn a_tall_formula_raises_and_lowers_its_ends_to_make_the_line_tall_enough() {
        let em = 18.0;
        let plan = room("$\\frac{a}{b}$", [14.0, 40.0, 14.0], em).unwrap();
        assert!(plan.rise > 0.0 && plan.drop > 0.0);
        // The raised character's top reaches the formula's top, the lowered
        // one's bottom its bottom.
        assert!((plan.rise + ASCENT * plan.size - 26.0).abs() < 1e-3);
        assert!((plan.drop + DESCENT * plan.size - 14.0).abs() < 1e-3);
        // Big characters need no lift.
        let flat = room("$x$", [40.0, 12.0, 0.5], em).unwrap();
        assert_eq!((flat.rise, flat.drop), (0.0, 0.0));
    }

    #[test]
    fn spaces_and_hyphens_never_keep_room_and_too_little_markdown_is_left_as_text() {
        let plan = room("$a - b$", [30.0, 14.0, 2.0], 18.0).unwrap();
        let source: Vec<u16> = "$a - b$".encode_utf16().collect();
        assert!(plan.kept.iter().all(|at| source[*at] != b' ' as u16 && source[*at] != b'-' as u16));
        assert!(room("$ $", [10.0, 10.0, 0.0], 18.0).is_none());
        assert!(room("$x$", [0.0, 10.0, 0.0], 18.0).is_none());
    }

    #[test]
    fn a_wide_picture_from_short_markdown_uses_every_character() {
        let plan = room("![](a.png)", [260.0, 150.0, 0.0], 18.0).unwrap();
        assert_eq!(plan.kept.len(), 10);
        assert!((plan.kept.len() as f32 * ADVANCE * plan.size - 260.0).abs() < 1e-3);
    }
}
