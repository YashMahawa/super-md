//! Block spacing for the GTK reader, modelled on the shared web reader CSS
//! (`src/styles.css`, `src/androidReader.css`) that the Qt edition renders.
//!
//! Each block has CSS-like margins that collapse with its neighbour's, plus
//! fixed padding/border that does not. Callouts and code blocks are boxes:
//! their padding separates child margins from the outside, and the box itself
//! is drawn by `decorations` with insets computed here.
use crate::decorations::{Decoration, Kind};
use gtk::{gdk, pango, prelude::*};
use std::cell::RefCell;
use std::collections::HashMap;

/// How far a wrapped row of code hangs in from its line's start (about
/// two characters of the code font).
pub(super) const CODE_HANG: i32 = 20;
pub(super) const MONO: &str = "JetBrains Mono, Noto Sans Mono, monospace";

pub(super) struct HeadingStyle {
    pub scale: f64,
    pub weight: i32,
    /// CSS letter spacing in em. GtkTextTag accepts only non-negative
    /// spacing, so the reader cannot tighten headings like Qt does.
    #[allow(dead_code)]
    pub tracking: f64,
    /// CSS line-height, or the reading leading when `None`.
    pub leading: Option<f64>,
    /// Margins in em of the heading's own size.
    pub above: f64,
    pub below: f64,
}

pub(super) const HEADINGS: [HeadingStyle; 6] = [
    HeadingStyle { scale: 2.0, weight: 800, tracking: -0.035, leading: Some(1.23), above: 0.25, below: 0.67 },
    HeadingStyle { scale: 1.5, weight: 700, tracking: -0.035, leading: Some(1.23), above: 1.75, below: 0.83 },
    HeadingStyle { scale: 1.17, weight: 700, tracking: -0.035, leading: Some(1.23), above: 1.75, below: 1.0 },
    HeadingStyle { scale: 1.0, weight: 700, tracking: 0.0, leading: None, above: 1.33, below: 1.33 },
    HeadingStyle { scale: 0.83, weight: 700, tracking: 0.0, leading: None, above: 1.67, below: 1.67 },
    HeadingStyle { scale: 0.67, weight: 700, tracking: 0.0, leading: None, above: 2.33, below: 2.33 },
];

/// Vertical space in pixels: `fixed` (padding, borders) never collapses,
/// `margin` collapses with the adjacent block's margin.
#[derive(Clone, Copy, Default)]
pub(super) struct Gap {
    pub fixed: f64,
    pub margin: f64,
}

impl Gap {
    pub(super) fn margin(margin: f64) -> Self {
        Self { fixed: 0.0, margin }
    }

    pub(super) fn max(self, margin: f64) -> Self {
        Self { fixed: self.fixed, margin: self.margin.max(margin) }
    }

    fn after(self, next: Gap) -> f64 {
        self.fixed + self.margin.max(next.margin) + next.fixed
    }

    /// Margins that meet across two of the Qt reader's windowed blocks: each
    /// block is its own `flow-root`, so they add instead of collapsing.
    fn beside(self, next: Gap) -> f64 {
        self.fixed + self.margin + next.margin + next.fixed
    }
}

/// A box edge: the outside margin, the padding+border inside, and the
/// decoration that draws the box.
#[derive(Clone, Copy)]
struct Edge {
    outside: f64,
    padding: f64,
    decoration: usize,
}

pub(super) struct Flow {
    pub start: i32,
    pub end: i32,
    pub list_depth: u8,
    pub top: Gap,
    pub bottom: Gap,
    /// Extra space above lines inside the block (display math, callout body).
    pub inner: Vec<(i32, Gap)>,
    pub code: bool,
    em: f64,
    opens: Vec<Edge>,
    closes: Vec<Edge>,
}

impl Flow {
    pub(super) fn new(start: i32, list_depth: u8, em: f64) -> Self {
        let paragraph = Gap::margin(0.95 * em);
        Self {
            start,
            end: start,
            list_depth,
            top: paragraph,
            bottom: paragraph,
            inner: Vec::new(),
            code: false,
            em,
            opens: Vec::new(),
            closes: Vec::new(),
        }
    }

    /// `.code-disclosure`: 16 px outside and a 1 px border; the summary sits
    /// at the top and `pre` adds 16 px padding below it.
    pub(super) fn code_box(&mut self, em: f64, decoration: usize) {
        let _ = em;
        self.code = true;
        self.top = Gap::default();
        self.bottom = Gap::default();
        self.opens.push(Edge { outside: 16.0, padding: 1.0, decoration });
        self.closes.push(Edge { outside: 16.0, padding: 17.0, decoration });
    }
}

/// `.callout`: 1.55em outside, 12/13 px padding plus a 1 px border, and the
/// last child keeps only `.3em` of its bottom margin.
pub(super) fn close_callout(flows: &mut [Flow], first: usize, em: f64, decoration: usize) {
    let outside = 1.55 * em;
    if let Some(flow) = flows.get_mut(first) {
        flow.opens.insert(0, Edge { outside, padding: 13.0, decoration });
    }
    if let Some(flow) = flows.last_mut() {
        if !flow.code {
            flow.bottom = Gap { fixed: flow.bottom.fixed, margin: 0.3 * em };
        }
        flow.closes.push(Edge { outside, padding: 14.0, decoration });
    }
}

/// Chromium's `ul` markers by depth: disc, circle, then square.
pub(super) fn bullet(depth: u8) -> char {
    match depth {
        0 | 1 => '•',
        2 => '◦',
        _ => '▪',
    }
}

/// Where a list item's first run has its task box (`☐ `/`☑ `, maybe after
/// an ordered item's "3. "): the glyph's byte offset and whether it is ticked.
pub(super) fn task_at(first: &str) -> Option<(usize, bool)> {
    let digits = first.chars().take_while(char::is_ascii_digit).count();
    let at = if digits > 0 && first[digits..].starts_with(". ") { digits + 2 } else { 0 };
    crate::task_box::marker(&first[at..]).map(|checked| (at, checked))
}

/// Bullet glyphs are scaled up to Chromium's disc (about .36em across).
pub(super) const BULLET_SCALE: f64 = 1.4;

/// The marker exactly as `preview_buffer` writes it: a bullet and an en
/// space, or the ordered number with its ". ".
pub(super) fn list_marker(block: &smd_document::Block) -> Option<String> {
    let first = block.runs.first()?.text.as_str();
    if first.starts_with("• ") {
        return Some(format!("{}\u{2002}", bullet(block.list_depth)));
    }
    if let Some((at, _)) = task_at(first) {
        return Some(format!("{}{}\u{2002}", &first[..at], &first[at..at + '☐'.len_utf8()]));
    }
    let digits = first.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && first[digits..].starts_with(". ") {
        return Some(first[..digits + 2].to_owned());
    }
    Some(String::new())
}

pub(super) struct Metrics {
    em: f64,
    natural: f64,
    family: String,
    lists: RefCell<HashMap<(u8, i32), gtk::TextTag>>,
}

impl Metrics {
    pub(super) fn new(em: f64) -> Self {
        let family = crate::fonts::ReadingFont::get()
            .and_then(|font| font.family())
            .unwrap_or_else(|| "Manrope".into());
        let context = gtk::Label::new(None).pango_context();
        let mut description = pango::FontDescription::from_string(&family);
        description.set_absolute_size(100.0 * f64::from(pango::SCALE));
        let metrics = context.metrics(Some(&description), None);
        let natural = f64::from(metrics.ascent() + metrics.descent()) / f64::from(pango::SCALE) / 100.0;
        Self {
            em,
            natural: if natural.is_finite() && natural > 0.5 { natural } else { 1.366 },
            family,
            lists: RefCell::new(HashMap::new()),
        }
    }

    /// Pango scales a line's natural (ascent + descent) height; CSS line-height
    /// is relative to the font size.
    pub(super) fn line_factor(&self, css: f64) -> f64 {
        css / self.natural
    }

    /// `.katex-display`: 1em margin plus .6em padding, inside a paragraph.
    pub(super) fn display_gap(&self) -> Gap {
        // KaTeX's struts add a few pixels around the tightly cropped images.
        Gap { fixed: 0.6 * self.em + 5.0, margin: self.em }
    }

    /// A task's `☐`/`☑` is scaled so its advance is the drawn box's side
    /// (`task_box::SIZE` em, whatever font the glyph falls back to); the
    /// glyph itself is transparent, `decorations` draws the box over it.
    pub(super) fn task_glyph_scale(&self) -> f64 {
        let natural = self.advance("☐");
        if natural > 0.0 { crate::task_box::SIZE * self.em / natural } else { 1.0 }
    }

    fn width(&self, text: &str) -> i32 {
        if let Some(at) = text.find(['☐', '☑']) {
            let (before, after) = (&text[..at], &text[at + '☐'.len_utf8()..]);
            return (self.advance(before) + crate::task_box::SIZE * self.em + self.advance(after)).round() as i32;
        }
        self.advance(text).round() as i32
    }

    fn advance(&self, text: &str) -> f64 {
        if text.is_empty() {
            return 0.0;
        }
        let layout = gtk::Label::new(None).create_pango_layout(Some(text));
        let mut description = pango::FontDescription::from_string(&self.family);
        description.set_absolute_size(self.em * f64::from(pango::SCALE));
        layout.set_font_description(Some(&description));
        let attributes = pango::AttrList::new();
        let mut features = pango::AttrFontFeatures::new("liga 0");
        features.set_start_index(0);
        features.set_end_index(u32::MAX);
        attributes.insert(features);
        // A bullet is drawn larger than the text; measure it the same way.
        if let Some(first) = text.chars().next().filter(|c| matches!(c, '•' | '◦' | '▪')) {
            let mut scale = pango::AttrFloat::new_scale(BULLET_SCALE);
            scale.set_start_index(0);
            scale.set_end_index(first.len_utf8() as u32);
            attributes.insert(scale);
        }
        layout.set_attributes(Some(&attributes));
        let (_, logical) = layout.extents();
        f64::from(logical.width()) / f64::from(pango::SCALE)
    }

    /// Later paragraphs of a list item (after display maths or a picture):
    /// the item's 40 px indent, with no hanging marker.
    pub(super) fn list_continuation_tag(&self, table: &gtk::TextTagTable, depth: u8) -> gtk::TextTag {
        self.lists
            .borrow_mut()
            .entry((depth, -1))
            .or_insert_with(|| {
                let tag = gtk::TextTag::builder()
                    .accumulative_margin(true)
                    .left_margin(40 * i32::from(depth))
                    .build();
                table.add(&tag);
                tag
            })
            .clone()
    }

    /// `ul`/`ol` indent each level by 40 px; the marker hangs outside.
    pub(super) fn list_tag(&self, table: &gtk::TextTagTable, depth: u8, marker: &str) -> gtk::TextTag {
        let width = self.width(marker);
        self.lists
            .borrow_mut()
            .entry((depth, width))
            .or_insert_with(|| {
                let tag = gtk::TextTag::builder()
                    .accumulative_margin(true)
                    // Pango hangs a negative indent: the first line starts at
                    // the margin and wrapped lines move right by the marker.
                    .left_margin((40 * i32::from(depth) - width).max(0))
                    .indent(-width)
                    .build();
                table.add(&tag);
                tag
            })
            .clone()
    }
}

/// The fill behind code blocks: a step deeper than the paper, in its tint.
/// Light paper uses the theme's own raised surface (darkening it by a flat
/// factor turned tinted paper grey); dark paper is darkened.
pub(super) fn code_background() -> gdk::RGBA {
    let surface = crate::appearance::Skin::role("surface");
    let light = 0.2126 * surface.red() + 0.7152 * surface.green() + 0.0722 * surface.blue() > 0.5;
    if light {
        let high = crate::appearance::Skin::role("surface-high");
        return gdk::RGBA::new(high.red(), high.green(), high.blue(), 1.0);
    }
    gdk::RGBA::new(surface.red() * 0.86, surface.green() * 0.86, surface.blue() * 0.86, 1.0)
}

fn spacing(
    buffer: &gtk::TextBuffer,
    cache: &mut HashMap<(bool, i32), gtk::TextTag>,
    offset: i32,
    above: bool,
    pixels: f64,
) {
    let pixels = pixels.round().max(0.0) as i32;
    if pixels == 0 {
        return;
    }
    let tag = cache.entry((above, pixels)).or_insert_with(|| {
        let tag = if above {
            gtk::TextTag::builder().pixels_above_lines(pixels).build()
        } else {
            gtk::TextTag::builder().pixels_below_lines(pixels).build()
        };
        buffer.tag_table().add(&tag);
        tag
    });
    let mut start = buffer.iter_at_offset(offset);
    start.set_line_offset(0);
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    end.forward_char();
    buffer.apply_tag(tag, &start, &end);
}

fn set_insets(decoration: &mut Decoration, top: Option<f64>, bottom: Option<f64>) {
    match &mut decoration.kind {
        Kind::Callout(_, inset, trim, _) | Kind::Code(inset, trim) => {
            if let Some(top) = top {
                *inset = top as f32;
            }
            if let Some(bottom) = bottom {
                *trim = bottom as f32;
            }
        }
        _ => {}
    }
}

/// Resolve collapsed margins into per-line pixel spacing and box insets.
/// `separated` mirrors the Qt reader's windowing of long notes (over 80,000
/// characters), where margins between top-level blocks never collapse.
pub(super) fn apply(buffer: &gtk::TextBuffer, flows: &[Flow], decorations: &mut [Decoration], separated: bool) {
    let mut cache = HashMap::new();
    let mut previous: Option<Gap> = None;
    let mut depth = 0usize;
    for (index, flow) in flows.iter().enumerate() {
        let continues_list = flow.list_depth > 0
            && index.checked_sub(1).and_then(|at| flows.get(at)).is_some_and(|before| before.list_depth > 0);
        let join = |previous: Gap, next: Gap| {
            if separated && depth == 0 && !continues_list {
                previous.beside(next)
            } else {
                previous.after(next)
            }
        };
        let mut top = flow.top;
        let mut bottom = flow.bottom;
        let before = index.checked_sub(1).and_then(|at| flows.get(at));
        let after = flows.get(index + 1);
        if flow.list_depth > 0 {
            // `li` has no margin; a top-level list has 1em, nested lists none.
            let previous_item = before.is_some_and(|before| before.list_depth > 0);
            let next_item = after.is_some_and(|after| after.list_depth > 0);
            let item_top = if previous_item || flow.list_depth > 1 {
                Gap::default()
            } else {
                Gap::margin(flow.em)
            };
            let item_bottom = if next_item {
                Gap::default()
            } else if flow.closes.is_empty() {
                Gap::margin(flow.em)
            } else {
                Gap::margin(0.3 * flow.em)
            };
            // An item that starts or ends with display maths keeps the
            // `.katex-display` margin and padding (fixed > 0) inside the `li`,
            // so the formula never touches the neighbouring item.
            let keep = |own: Gap, item: Gap| {
                if own.fixed > 0.0 {
                    Gap { fixed: own.fixed, margin: own.margin.max(item.margin) }
                } else {
                    item
                }
            };
            top = keep(flow.top, item_top);
            bottom = keep(flow.bottom, item_bottom);
        }
        let above = if let Some(outer) = flow.opens.first() {
            let gap = previous.map_or(outer.outside, |previous| join(previous, Gap::margin(outer.outside)));
            let mut inset = gap;
            for (position, edge) in flow.opens.iter().enumerate() {
                if position > 0 {
                    inset += edge.outside;
                }
                set_insets(&mut decorations[edge.decoration], Some(inset), None);
                inset += edge.padding;
            }
            inset + top.fixed + top.margin
        } else {
            previous.map_or(top.fixed + top.margin, |previous| join(previous, top))
        };
        depth += flow.opens.len();
        depth = depth.saturating_sub(flow.closes.len());
        spacing(buffer, &mut cache, flow.start, true, above);
        for &(offset, gap) in &flow.inner {
            if offset > flow.start && offset < flow.end {
                spacing(buffer, &mut cache, offset, true, gap.fixed + gap.margin);
            }
        }
        if flow.closes.is_empty() {
            previous = Some(bottom);
        } else {
            let mut stops = Vec::new();
            let mut below = bottom.fixed + bottom.margin;
            for (position, edge) in flow.closes.iter().enumerate() {
                if position > 0 {
                    below += flow.closes[position - 1].outside;
                }
                below += edge.padding;
                stops.push(below);
            }
            for (edge, stop) in flow.closes.iter().zip(&stops) {
                set_insets(&mut decorations[edge.decoration], None, Some(below - stop));
            }
            spacing(buffer, &mut cache, (flow.end - 1).max(flow.start), false, below);
            previous = Some(Gap::margin(flow.closes.last().map_or(0.0, |edge| edge.outside)));
        }
    }
}
