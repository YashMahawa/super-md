use crate::live_inline::Art;
use smd_document::{live_elements_html, live_layout, LiveDecoration, LiveStyle};
use std::ffi::c_void;
use std::ops::Range;
use std::ptr::null_mut;
use windows::core::{IUnknown, Interface};
use windows::Win32::{Foundation::COLORREF, UI::Controls::RichEdit::*};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        CreatePen, CreateSolidBrush, DeleteObject, Ellipse, FillRect, GetDC, GetStockObject, InvalidateRect, Polyline,
        Rectangle, ReleaseDC, RoundRect, SelectObject, HDC, NULL_BRUSH, PS_SOLID,
    },
    UI::{
        Controls::{EM_CHARFROMPOS, EM_GETRECT, EM_GETSEL, EM_LINEINDEX, EM_POSFROMCHAR, EM_SETSEL},
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{GetClientRect, SendMessageW, WM_SETREDRAW},
    },
};

/// One of Live's rendered blocks (see `live_blocks`) in the editor.
pub struct Shown {
    pub markdown: String,
    /// The block's first byte in the note, and the indent taken off its lines.
    pub note_byte: usize,
    pub dedent: usize,
    /// UTF-16 offsets: each line's start, and the end of the last line.
    pub lines: Vec<i32>,
    pub end: i32,
    /// The block's last line is the note's last line.
    pub at_end: bool,
    /// Its Markdown shows: the caret is on one of its lines.
    pub revealed: bool,
    /// Pixels kept for the rendered block on its first line.
    pub height: i32,
}

impl Shown {
    pub fn range(&self) -> Range<i32> {
        self.lines[0]..self.end
    }

    /// Where each line ends (its newline), for measuring hairline lines.
    pub fn line_ends(&self) -> Vec<i32> {
        self.lines
            .iter()
            .skip(1)
            .map(|start| start - 1)
            .chain([self.end])
            .collect()
    }
}

/// An inline formula or picture (see `live_inline`) in the editor.
pub struct Placed {
    /// Its Markdown, in UTF-16 offsets.
    pub range: Range<i32>,
    pub art: Art,
    /// Its Markdown shows: the caret is on its line.
    pub revealed: bool,
    /// Width, height and depth below the baseline, in logical pixels.
    pub size: [f32; 3],
    /// The characters keeping its room (UTF-16 offsets), when it is drawn.
    pub kept: Vec<i32>,
    pub room: Option<crate::live_inline::Room>,
}

/// Live's look, beyond the text: rules, bullets, task boxes and blocks.
#[derive(Clone, Copy)]
pub struct Ink {
    pub text: u32,
    pub accent: u32,
    pub canvas: u32,
    pub outline: u32,
}

pub struct Projection {
    markers: Vec<Range<i32>>,
    line: Range<i32>,
    line_starts: Vec<i32>,
    end: i32,
    styled: Range<i32>,
    em: u32,
    /// Source mode, as GTK's: Live's styling with every Markdown mark shown
    /// in a faint ink, one font size, nothing hidden.
    source: bool,
    ink: Ink,
    shown: Vec<Shown>,
    /// A bullet's `-` (drawn as a disc off the caret's line) and its depth;
    /// depth 0 for a task item's `-`, hidden with no disc: its box stands in
    /// for the bullet, as in Read.
    bullets: Vec<(i32, u8)>,
    /// A task's `[ ]` or `[x]` (drawn as a box off the caret's line).
    boxes: Vec<(Range<i32>, bool)>,
    /// `---` lines, drawn as a rule off the caret's line; level 2 headings,
    /// underlined as Read's.
    rules: Vec<Range<i32>>,
    heading_rules: Vec<Range<i32>>,
    /// Inline formulas and pictures whose pictures are ready.
    inline: Vec<Placed>,
    /// Source and Split: the text styled and its styled ranges (a span's
    /// style, or None for a grammar wave), so typing restyles only the
    /// stretch it changed.
    text: String,
    styles: Vec<(Range<i32>, Option<LiveStyle>)>,
    faint: Option<u32>,
    /// Pictures inline items near the viewport still wait for.
    missing: Vec<Art>,
}

/// Rule-height lines: one pixel's worth of twips at 96 dpi.
const HAIRLINE_TWIPS: i32 = 15;
/// GTK's quote margins and the gap Read leaves under a level 2 heading.
const QUOTE_TWIPS: i32 = 24 * 15;
/// Read's list indent per level.
const LIST_TWIPS: i32 = 40 * 15;
const HEADING_GAP_TWIPS: i32 = 8 * 15;

impl Projection {
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn install(
        edit: HWND,
        text: &str,
        caret: i32,
        top: i32,
        ink: Ink,
        em: u32,
        source: Option<u32>,
        heights: &dyn Fn(&str) -> Option<i32>,
        art: &dyn Fn(&Art) -> Option<Option<[f32; 3]>>,
        previous: Option<&Projection>,
    ) -> Option<Self> {
        let accent = ink.accent;
        let canvas = ink.canvas;
        let ink_text = ink.text;
        let faint = source;
        let source = faint.is_some();
        let quiet = blend(ink_text, canvas, 55);
        let mut markers = Vec::new();
        let (spans, decorations) = live_layout(text, true);
        let mut bullets = std::collections::HashMap::new();
        let mut callouts = Vec::new();
        let mut rule_bytes = Vec::new();
        let mut heading_bytes = Vec::new();
        for decoration in &decorations {
            match decoration {
                // Rich Edit still holds the source's list markers.
                LiveDecoration::Bullet(range, depth) => {
                    bullets.insert(range.start, *depth);
                }
                LiveDecoration::Callout(range, kind) => callouts.push((range.clone(), kind.clone())),
                LiveDecoration::Rule(range) => rule_bytes.push(range.clone()),
                LiveDecoration::HeadingRule(range) => heading_bytes.push(range.clone()),
            }
        }
        let offsets = edited_offsets(text);
        let end = offsets[text.len()];
        let line_starts: Vec<i32> = [0]
            .into_iter()
            .chain(
                text.match_indices('\n')
                    .map(|(newline, _)| offsets[newline + 1]),
            )
            .collect();
        let line = caret_line(&line_starts, end, caret);
        // Rich Edit relayouts formatting ranges. Style a bounded band around
        // the viewport so entering Live remains responsive on long notes.
        let top = top.clamp(0, end);
        let start = caret_line(&line_starts, end, top.saturating_sub(900)).start;
        let limit = caret_line(&line_starts, end, top.saturating_add(2400))
            .end
            .min(end);
        let mut styled = start..limit;
        let dpi = GetDpiForWindow(edit).max(96) as i32;
        // The blocks Read draws in place of their lines, as GTK's Live.
        let mut shown = Vec::new();
        let elements = if source { Vec::new() } else { live_elements_html(text) };
        let projected = if source {
            Vec::new()
        } else {
            crate::live_blocks::projected_with(text, &elements, &spans, &decorations)
        };
        let block_bytes: Vec<Range<usize>> = projected.iter().map(|block| block.bytes.clone()).collect();
        if !source {
            for block in projected {
                let range = offsets[block.bytes.start]..offsets[block.bytes.end];
                if range.start >= styled.end || range.end < styled.start {
                    continue;
                }
                let lines: Vec<i32> = line_starts
                    .iter()
                    .copied()
                    .filter(|start| range.start <= *start && *start <= range.end)
                    .collect();
                if lines.is_empty() {
                    continue;
                }
                let revealed = crate::live_blocks::revealed(&range, &line);
                let height = heights(&block.markdown).unwrap_or_else(|| {
                    (crate::live_blocks::estimate(block.kind, block.lines(), em as f32) * dpi as f32 / 96.0)
                        .round() as i32
                });
                shown.push(Shown {
                    markdown: block.markdown,
                    note_byte: block.bytes.start,
                    dedent: block.dedent,
                    lines,
                    end: range.end,
                    at_end: !text[block.bytes.end..].contains('\n'),
                    revealed,
                    height: height.max(1),
                });
                // The whole block is styled and cleared together.
                styled.start = styled.start.min(range.start);
                styled.end = styled.end.max((range.end + 1).min(end));
            }
        }
        let rendered = |at: i32| shown.iter().any(|block| !block.revealed && block.lines[0] <= at && at <= block.end);
        // Inline formulas and pictures, drawn where their pictures are ready.
        let mut inline = Vec::new();
        let mut missing = Vec::new();
        for item in crate::live_inline::inline(text, &elements, &block_bytes, &spans) {
            let range = offsets[item.bytes.start]..offsets[item.bytes.end];
            if !overlaps(&range, &styled) {
                continue;
            }
            let picture = match art(&item.art) {
                None => {
                    if !missing.contains(&item.art) {
                        missing.push(item.art.clone());
                    }
                    continue;
                }
                Some(None) => continue,
                Some(Some(picture)) => picture,
            };
            let size = crate::live_inline::size(&item.art, picture, em as f32, item.scale, item.sized);
            let room = crate::live_inline::room(&text[item.bytes.clone()], size, em as f32 * item.scale);
            let kept = room
                .as_ref()
                .map(|room| room.kept.iter().map(|at| range.start + *at as i32).collect())
                .unwrap_or_default();
            inline.push(Placed {
                revealed: crate::live_blocks::revealed(&range, &line),
                range,
                art: item.art,
                size,
                kept,
                room,
            });
        }
        let in_code: Vec<Range<usize>> = spans
            .iter()
            .filter(|span| span.style == LiveStyle::Code)
            .map(|span| span.bytes.clone())
            .collect();

        let skip: Vec<Range<usize>> = spans
            .iter()
            .filter(|span| matches!(span.style, LiveStyle::Code | LiveStyle::Math | LiveStyle::MathCommand | LiveStyle::Link | LiveStyle::Properties | LiveStyle::Marker))
            .map(|span| span.bytes.clone())
            .collect();
        let grammar = if GRAMMAR.load(std::sync::atomic::Ordering::Relaxed) {
            grammar_ranges(text, &skip)
                .into_iter()
                .map(|bytes| offsets[bytes.start]..offsets[bytes.end])
                .filter(|range| overlaps(range, &styled))
                .collect()
        } else {
            Vec::new()
        };
        let styles: Vec<(Range<i32>, Option<LiveStyle>)> = if source {
            spans
                .iter()
                .map(|span| (offsets[span.bytes.start]..offsets[span.bytes.end], Some(span.style)))
                .filter(|(range, _)| range.start < styled.end && styled.start < range.end)
                .chain(grammar.iter().map(|range| (range.clone(), None)))
                .collect()
        } else {
            Vec::new()
        };
        // Typing in Source or Split restyles only what it changed, when the
        // styling around it is the same as before (shifted by the edit).
        let paint = previous
            .filter(|previous| {
                source
                    && previous.em == em
                    && previous.faint == faint
                    && (previous.ink.text, previous.ink.accent, previous.ink.canvas) == (ink_text, accent, canvas)
            })
            .and_then(|previous| {
                let (prefix, old_end, new_end) = crate::split_sync::edit_window(&previous.text, text);
                let start = offsets[prefix];
                let new_end = offsets[new_end];
                let delta = new_end - (start + previous.text[prefix..old_end].encode_utf16().count() as i32);
                // Whole lines: grammar and marks are per line.
                let first = caret_line(&line_starts, end, start).start;
                let last = caret_line(&line_starts, end, new_end).end.min(end);
                let shifted = |at: i32| if at >= last - delta { at + delta } else { at };
                if shifted(previous.styled.start) != styled.start || shifted(previous.styled.end) != styled.end {
                    return None;
                }
                let todo = crate::split_sync::restyle(&previous.styles, &styles, first..last - delta, first..last)?;
                Some(todo.start.max(styled.start)..todo.end.min(styled.end))
            })
            .unwrap_or_else(|| styled.clone());
        // What the last pass styled outside this one goes back to plain.
        let leftovers: Vec<Range<i32>> = previous
            .map(|previous| {
                let old = previous.styled.start.min(end)..previous.styled.end.min(end);
                [old.start..old.end.min(styled.start), old.start.max(styled.end)..old.end]
                    .into_iter()
                    .filter(|range| range.start < range.end)
                    .collect()
            })
            .unwrap_or_default();
        let mut dashes = Vec::new();
        let mut boxes = Vec::new();
        let mut quotes = Vec::new();
        batch(edit, || {
            if let Some(previous) = previous {
                let style = if previous.source { plain(ink_text) } else { normal(ink_text, previous.em) };
                for range in &leftovers {
                    apply(edit, range, style);
                    paragraph(edit, range, reset_paragraph());
                }
            }
            if paint.is_empty() {
                return;
            }
            apply(edit, &paint, if source { plain(ink_text) } else { normal(ink_text, em) });
            paragraph(edit, &paint, reset_paragraph());
            if !grammar.is_empty() {
                let mut wave = CHARFORMAT2W::default();
                wave.Base.dwMask = CFM_UNDERLINE | CFM_UNDERLINETYPE;
                wave.Base.dwEffects = CFE_UNDERLINE;
                wave.bUnderlineType = 8;
                wave.bUnderlineColor = 2;
                for range in &grammar {
                    if overlaps(range, &paint) {
                        apply(edit, &(range.start.max(paint.start)..range.end.min(paint.end)), wave);
                    }
                }
            }
            for span in &spans {
                let start = offsets[span.bytes.start];
                let end = offsets[span.bytes.end];
                if start >= paint.end || end <= paint.start {
                    continue;
                }
                if span.style == LiveStyle::Marker {
                    if let Some(faint) = faint {
                        let mut style = CHARFORMAT2W::default();
                        style.Base.dwMask = CFM_COLOR;
                        style.Base.crTextColor = COLORREF(faint);
                        apply(edit, &(start.max(paint.start)..end.min(paint.end)), style);
                        continue;
                    }
                    if let Some(depth) = bullets.get(&span.bytes.end) {
                        // The `-` keeps its room, drawn over as a disc.
                        if !rendered(start) {
                            dashes.push((start, *depth));
                        }
                        continue;
                    }
                    if rendered(start) {
                        continue;
                    }
                    let mut offset = start;
                    for part in text[span.bytes.clone()].split_inclusive('\n') {
                        let visible = part.trim_end_matches('\n').encode_utf16().count() as i32;
                        let marker = offset..offset + visible;
                        if visible > 0 && overlaps(&marker, &styled) {
                            show_marker(edit, &marker, &line);
                            markers.push(marker);
                        }
                        offset += part.encode_utf16().count() as i32;
                    }
                    continue;
                }
                if span.style == LiveStyle::Quote && !source && !rendered(start) {
                    quotes.push(start..end);
                }
                let accent = if span.style == LiveStyle::CalloutTitle {
                    callouts
                        .iter()
                        .find(|(range, _)| range.contains(&span.bytes.start))
                        .map_or(accent, |(_, kind)| callout_accent(kind, accent, ink_text))
                } else {
                    accent
                };
                let format = if source { source_span(span.style, accent) } else { format_span(span.style, accent, em, quiet) };
                if let Some(format) = format {
                    apply(
                        edit,
                        &(start.max(paint.start)..end.min(paint.end)),
                        format,
                    );
                }
            }
            if source {
                return;
            }
            for quote in &quotes {
                let mut format = PARAFORMAT2::default();
                format.Base.dwMask = PFM_STARTINDENT | PFM_RIGHTINDENT;
                format.Base.dxStartIndent = QUOTE_TWIPS;
                format.Base.dxRightIndent = QUOTE_TWIPS;
                paragraph(edit, &(quote.start.max(styled.start)..quote.end.min(styled.end)), format);
            }
            // Nested list items: Read's 40 px per level (the top level keeps
            // its place at the margin, its bullet or box in the `- ` room).
            for span in &spans {
                let LiveStyle::ListItem(depth, _) = span.style else { continue };
                let range = offsets[span.bytes.start]..offsets[span.bytes.end];
                if depth < 2 || !overlaps(&range, &paint) || rendered(range.start) {
                    continue;
                }
                let quoted = quotes.iter().any(|quote| overlaps(quote, &range));
                let mut format = PARAFORMAT2::default();
                format.Base.dwMask = PFM_STARTINDENT;
                format.Base.dxStartIndent = LIST_TWIPS * (i32::from(depth.min(6)) - 1) + if quoted { QUOTE_TWIPS } else { 0 };
                paragraph(edit, &(range.start.max(paint.start)..range.end.min(paint.end)), format);
            }
            for heading in &heading_bytes {
                let at = offsets[heading.start];
                if overlaps(&(at..at + 1), &styled) && !rendered(at) {
                    let mut format = PARAFORMAT2::default();
                    format.Base.dwMask = PFM_SPACEAFTER;
                    format.dySpaceAfter = HEADING_GAP_TWIPS;
                    paragraph(edit, &(at..at), format);
                }
            }
            // Task boxes: `[ ]` on list lines, outside code.
            let mut byte = 0;
            for (index, text_line) in text.split('\n').enumerate() {
                let line_start = line_starts[index];
                let next = byte + text_line.len() + 1;
                if line_start >= styled.end {
                    break;
                }
                if line_start >= styled.start
                    && !rendered(line_start)
                    && !in_code.iter().any(|code| code.start < byte + text_line.len() && byte < code.end)
                {
                    if let Some((bytes, checked)) = crate::live_blocks::task_box(text_line) {
                        let range = offsets[byte + bytes.start]..offsets[byte + bytes.end];
                        boxes.push((range, checked));
                    }
                }
                byte = next;
            }
            // A task's box replaces its bullet: the `-` keeps its room, unpainted.
            for (dash, depth) in dashes.iter_mut() {
                let at = caret_line(&line_starts, end, *dash);
                if boxes.iter().any(|(range, _)| at.start <= range.start && range.start <= at.end && *dash < range.start) {
                    *depth = 0;
                }
            }
            for (dash, _) in &dashes {
                hide_drawn(edit, &(*dash..*dash + 1), &line, canvas, ink_text);
            }
            for (range, _) in &boxes {
                style_box(edit, range, &line, canvas, ink_text, em);
            }
            // Rendered blocks: their text hidden, their first line as tall
            // as Read's picture of them, the rest hairlines.
            for block in shown.iter().filter(|block| !block.revealed) {
                collapse(edit, block, dpi);
            }
            for item in inline.iter().filter(|item| !item.revealed) {
                keep_room(edit, item, canvas);
            }
        })?;
        // A drawn item's marks stay hidden until it is revealed as a whole.
        markers.retain(|marker| !inline.iter().any(|item| !item.revealed && item.room.is_some() && overlaps(marker, &item.range)));
        let rules = rule_bytes
            .iter()
            .map(|range| offsets[range.start]..offsets[range.end])
            .filter(|range| overlaps(&(range.start..range.end + 1), &styled) && !rendered(range.start))
            .collect();
        let heading_rules = heading_bytes
            .iter()
            .map(|range| offsets[range.start]..offsets[range.end])
            .filter(|range| overlaps(&(range.start..range.end + 1), &styled) && !rendered(range.start))
            .collect();
        Some(Self {
            markers,
            line,
            line_starts,
            end,
            styled,
            em,
            source,
            ink,
            shown,
            bullets: dashes,
            boxes,
            rules,
            heading_rules,
            inline,
            missing,
            text: if source { text.to_owned() } else { String::new() },
            styles,
            faint,
        })
    }

    /// Pictures inline items wait for.
    pub fn missing(&self) -> Vec<Art> {
        self.missing.clone()
    }

    pub fn viewport_changed(&self, top: i32) -> bool {
        top < self.styled.start || (self.styled.end < self.end && top + 800 >= self.styled.end)
    }

    /// The caret moved. True when a rendered block must show its Markdown
    /// or go back to rendered: the caller installs Live again.
    pub unsafe fn follow(&mut self, edit: HWND, caret: i32) -> bool {
        if self.source {
            return false;
        }
        let line = caret_line(&self.line_starts, self.end, caret);
        if line == self.line {
            return false;
        }
        if self
            .shown
            .iter()
            .any(|block| block.revealed != crate::live_blocks::revealed(&block.range(), &line))
            || self
                .inline
                .iter()
                .any(|item| item.room.is_some() && item.revealed != crate::live_blocks::revealed(&item.range, &line))
        {
            return true;
        }
        let (canvas, text) = (self.ink.canvas, self.ink.text);
        let near = |range: &Range<i32>| overlaps(range, &self.line) || overlaps(range, &line);
        if batch(edit, || {
            for marker in self.markers.iter().filter(|marker| near(marker)) {
                show_marker(edit, marker, &line);
            }
            for (dash, _) in self.bullets.iter().filter(|(dash, _)| near(&(*dash..*dash + 1))) {
                hide_drawn(edit, &(*dash..*dash + 1), &line, canvas, text);
            }
            for (range, _) in self.boxes.iter().filter(|(range, _)| near(range)) {
                style_box(edit, range, &line, canvas, text, self.em);
            }
        })
        .is_some()
        {
            self.line = line;
        }
        false
    }

    pub unsafe fn clear(&self, edit: HWND, ink: u32) {
        let style = if self.source { plain(ink) } else { normal(ink, self.em) };
        batch(edit, || {
            apply(edit, &self.styled, style);
            paragraph(edit, &self.styled, reset_paragraph());
        });
    }

    /// Rendered blocks (not showing their Markdown), in order.
    pub fn rendered(&self) -> impl Iterator<Item = &Shown> {
        self.shown.iter().filter(|block| !block.revealed)
    }

    pub fn shown_mut(&mut self, first_line: i32) -> Option<&mut Shown> {
        self.shown.iter_mut().find(|block| block.lines[0] == first_line)
    }

    /// The task box at `character` drawn off the caret's line: its range and
    /// whether it is ticked.
    pub fn box_at(&self, character: i32) -> Option<(Range<i32>, bool)> {
        self.boxes
            .iter()
            .find(|(range, _)| range.start <= character && character <= range.end && !overlaps(range, &self.line))
            .cloned()
    }

    /// Draw what Rich Edit cannot: rules, bullets and task boxes, over a
    /// fresh paint of the editor.
    pub unsafe fn paint(&self, edit: HWND, art: &mut crate::live_art::LiveArt) {
        if self.source {
            return;
        }
        let mut client = RECT::default();
        GetClientRect(edit, &mut client);
        let mut page = RECT::default();
        SendMessageW(edit, EM_GETRECT, 0, (&mut page as *mut RECT) as isize);
        let first = character_at(edit, page.left, client.top);
        let last = character_at(edit, page.right, client.bottom).saturating_add(1);
        let visible = |at: i32| first <= at && at <= last;
        let dpi = GetDpiForWindow(edit).max(96) as i32;
        let em = (self.em as i32 * dpi / 96).max(8);
        let line_height = |at: i32| -> (i32, i32) {
            let top = position(edit, at).y;
            let line = SendMessageW(edit, EM_EXLINEFROMCHAR, 0, at as isize);
            let next = SendMessageW(edit, EM_LINEINDEX, (line + 1) as usize, 0);
            let height = if next > at as isize {
                position(edit, next as i32).y - top
            } else {
                0
            };
            (top, if height > 0 { height } else { em * 4 / 3 })
        };
        let dc = GetDC(edit);
        let pixel = (dpi / 96).max(1);
        for rule in self.rules.iter().filter(|rule| visible(rule.end) && !overlaps(&(rule.start..rule.end + 1), &self.line)) {
            let (top, height) = line_height(rule.end);
            fill(dc, page.left, top + height / 2, page.right, top + height / 2 + pixel, blend(self.ink.text, self.ink.canvas, 72));
        }
        for heading in self.heading_rules.iter().filter(|heading| visible(heading.end)) {
            let (top, height) = line_height(heading.end);
            let gap = HEADING_GAP_TWIPS * dpi / 1440;
            let y = top + height - gap / 2;
            fill(dc, page.left, y, page.right, y + pixel, self.ink.outline);
        }
        let brush_pen = |color: u32| (CreateSolidBrush(color), CreatePen(PS_SOLID, (dpi * 3 / 192).max(1), color));
        for (dash, depth) in self.bullets.iter().filter(|(dash, depth)| *depth > 0 && visible(*dash) && !(self.line.start..self.line.end).contains(dash)) {
            let at = position(edit, *dash);
            let after = position(edit, dash + 1);
            let width = if after.y == at.y && after.x > at.x { after.x - at.x } else { em / 2 };
            let (top, height) = line_height(*dash);
            let size = (em * 34 / 100).max(4);
            let (cx, cy) = (at.x + width / 2, top + height * 53 / 100);
            let color = blend(self.ink.text, self.ink.canvas, 80);
            let (brush, pen) = brush_pen(color);
            let old_pen = SelectObject(dc, pen as _);
            let old_brush = SelectObject(dc, if *depth == 2 { GetStockObject(NULL_BRUSH) } else { brush as _ });
            let (left, top) = (cx - size / 2, cy - size / 2);
            if *depth >= 3 {
                Rectangle(dc, left, top, left + size, top + size);
            } else {
                Ellipse(dc, left, top, left + size, top + size);
            }
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            DeleteObject(brush as _);
            DeleteObject(pen as _);
        }
        for (range, checked) in self.boxes.iter().filter(|(range, _)| visible(range.start) && !overlaps(range, &self.line)) {
            let start = position(edit, range.start);
            let after = position(edit, range.end);
            let width = if after.y == start.y && after.x > start.x { after.x - start.x } else { em };
            let (top, height) = line_height(range.start);
            let size = (em * 92 / 100).min(height * 85 / 100).max(8);
            let left = start.x + (width - size) / 2;
            let top = top + (height - size) * 55 / 100;
            let radius = size * 2 / 7;
            let (fill_color, edge) = if *checked {
                (self.ink.accent, self.ink.accent)
            } else {
                (self.ink.canvas, blend(self.ink.text, self.ink.canvas, 62))
            };
            let (brush, pen) = brush_pen(edge);
            let inner = CreateSolidBrush(fill_color);
            let old_pen = SelectObject(dc, pen as _);
            let old_brush = SelectObject(dc, inner as _);
            RoundRect(dc, left, top, left + size, top + size, radius, radius);
            if *checked {
                let tick = CreatePen(PS_SOLID, (size / 8).max(2), self.ink.canvas);
                SelectObject(dc, tick as _);
                let mut points = [
                    POINT { x: left + size * 26 / 100, y: top + size * 52 / 100 },
                    POINT { x: left + size * 43 / 100, y: top + size * 69 / 100 },
                    POINT { x: left + size * 75 / 100, y: top + size * 34 / 100 },
                ];
                Polyline(dc, points.as_mut_ptr(), 3);
                SelectObject(dc, pen as _);
                DeleteObject(tick as _);
            }
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            DeleteObject(brush as _);
            DeleteObject(inner as _);
            DeleteObject(pen as _);
        }
        // Inline formulas and pictures over the room their Markdown keeps:
        // left at the first kept character, on the line's baseline.
        let drawn: Vec<&Placed> = self
            .inline
            .iter()
            .filter(|item| !item.revealed && item.kept.len() >= 3 && visible(item.range.start))
            .collect();
        if !drawn.is_empty() {
            if let Some(doc) = document(edit) {
                let scale = dpi as f32 / 96.0;
                for item in drawn {
                    let (Some(left), Some(base)) = (point(&doc, item.kept[0]), point(&doc, item.kept[1])) else {
                        continue;
                    };
                    let [width, height, descent] = item.size.map(|value| value * scale);
                    let (width, height) = (width.round() as i32, height.round() as i32);
                    let top = base.y - (height as f32 - descent).round() as i32;
                    art.paint(dc, &item.art, left.x, top, width, height);
                }
            }
        }
        ReleaseDC(edit, dc);
    }
}

/// A character's left edge on its line's baseline, in client pixels.
unsafe fn point(doc: &ITextDocument, at: i32) -> Option<POINT> {
    // tomStart | TA_BASELINE | tomClientCoord | tomAllowOffClient
    let range = doc.Range(at, at + 1).ok()?;
    let mut point = POINT::default();
    range
        .GetPoint(tomConstants(32 | 24 | 256 | 512), &mut point.x, &mut point.y)
        .ok()?;
    Some(point)
}

/// Keep an inline item's room (see `live_inline::room`): its Markdown
/// hidden but for a few characters in the page's colour, sized to the
/// picture's width, the first raised and the last lowered to its height.
unsafe fn keep_room(edit: HWND, item: &Placed, canvas: u32) {
    let Some(room) = item.room.as_ref() else { return };
    // Kept characters first, then the gaps between them: Rich Edit moves a
    // selection out of hidden text, so nothing is selected inside it.
    let last = item.kept.len() - 1;
    for (index, at) in item.kept.iter().enumerate() {
        let mut style = CHARFORMAT2W::default();
        style.Base.dwMask = CFM_HIDDEN | CFM_BOLD | CFM_ITALIC | CFM_UNDERLINE | CFM_STRIKEOUT | CFM_COLOR | CFM_OFFSET;
        style.Base.crTextColor = COLORREF(canvas);
        face(&mut style, "JetBrains Mono");
        size(&mut style, ((room.size * 15.0).round() as i32).max(1));
        style.Base.yOffset = if index == 0 {
            (room.rise * 15.0).round() as i32
        } else if index == last {
            -(room.drop * 15.0).round() as i32
        } else {
            0
        };
        apply(edit, &(*at..*at + 1), style);
    }
    let mut hide = CHARFORMAT2W::default();
    hide.Base.dwMask = CFM_HIDDEN;
    hide.Base.dwEffects = CFE_HIDDEN;
    let mut from = item.range.start;
    for at in item.kept.iter().copied().chain([item.range.end]) {
        if at > from {
            apply(edit, &(from..at), hide);
        }
        from = at + 1;
    }
}

/// Make room for a rendered block (see `live_blocks::plan`): its text
/// hidden, the first line `block.height` pixels tall, the rest hairlines.
unsafe fn collapse(edit: HWND, block: &Shown, dpi: i32) {
    let mut hide = CHARFORMAT2W::default();
    hide.Base.dwMask = CFM_HIDDEN;
    hide.Base.dwEffects = CFE_HIDDEN;
    let ends = block.line_ends();
    let plan = crate::live_blocks::plan(block.lines.len(), block.at_end);
    for ((start, end), kind) in block.lines.iter().zip(&ends).zip(plan) {
        apply(edit, &(*start..*end), hide);
        let twips = match kind {
            crate::live_blocks::Line::Reserved => block.height * 1440 / dpi,
            crate::live_blocks::Line::Hairline => (HAIRLINE_TWIPS * 96 / dpi).max(1),
            crate::live_blocks::Line::Normal => continue,
        };
        paragraph(edit, &(*start..*start), exact(twips));
    }
}

/// A rendered block's first line, made `height` pixels tall.
pub unsafe fn reserve(edit: HWND, block: &Shown) {
    let dpi = GetDpiForWindow(edit).max(96) as i32;
    let at = block.lines[0];
    batch(edit, || paragraph(edit, &(at..at), exact(block.height * 1440 / dpi)));
}

fn exact(twips: i32) -> PARAFORMAT2 {
    let mut format = PARAFORMAT2::default();
    format.Base.dwMask = PFM_LINESPACING;
    format.bLineSpacingRule = 4;
    format.dyLineSpacing = twips.max(1);
    format
}

fn reset_paragraph() -> PARAFORMAT2 {
    let mut format = PARAFORMAT2::default();
    format.Base.dwMask = PFM_LINESPACING | PFM_STARTINDENT | PFM_RIGHTINDENT | PFM_SPACEAFTER;
    format
}

unsafe fn paragraph(edit: HWND, range: &Range<i32>, mut format: PARAFORMAT2) {
    format.Base.cbSize = std::mem::size_of::<PARAFORMAT2>() as u32;
    SendMessageW(edit, EM_SETSEL, range.start as usize, range.end as isize);
    SendMessageW(edit, EM_SETPARAFORMAT, 0, (&format as *const PARAFORMAT2) as isize);
}

/// A drawn mark's own characters: in the page's colour (keeping their
/// room) off the caret's line, in the text's on it.
/// A task's `[ ]`/`[x]`: hidden under its drawn box off the caret's line.
/// `[x]` is wider than `[ ]` in the body font, which moved a ticked box
/// (and its text) right, so off the caret's line the middle is a half-size
/// mono cell, the same for both; on the caret's line it reads as typed.
unsafe fn style_box(edit: HWND, range: &Range<i32>, active: &Range<i32>, canvas: u32, text: u32, em: u32) {
    hide_drawn(edit, range, active, canvas, text);
    if range.end - range.start == 3 {
        let mut even = CHARFORMAT2W::default();
        if overlaps(range, active) {
            face(&mut even, crate::fonts::body());
            size(&mut even, (em * 15) as i32);
        } else {
            face(&mut even, "JetBrains Mono");
            size(&mut even, (em * 15 / 2) as i32);
        }
        apply(edit, &(range.start + 1..range.start + 2), even);
    }
}

unsafe fn hide_drawn(edit: HWND, range: &Range<i32>, active: &Range<i32>, canvas: u32, text: u32) {
    let mut style = CHARFORMAT2W::default();
    style.Base.dwMask = CFM_COLOR;
    style.Base.crTextColor = COLORREF(if overlaps(range, active) { text } else { canvas });
    apply(edit, range, style);
}

pub unsafe fn position(edit: HWND, character: i32) -> POINT {
    let mut point = POINT::default();
    SendMessageW(edit, EM_POSFROMCHAR, (&mut point as *mut POINT) as usize, character as isize);
    point
}

pub unsafe fn character_at(edit: HWND, x: i32, y: i32) -> i32 {
    let point = POINT { x, y };
    SendMessageW(edit, EM_CHARFROMPOS, 0, (&point as *const POINT) as isize) as i32
}

unsafe fn fill(dc: HDC, left: i32, top: i32, right: i32, bottom: i32, color: u32) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, &RECT { left, top, right, bottom }, brush);
    DeleteObject(brush as _);
}

/// `a` mixed with `b`: `percent` of `a`.
pub fn blend(a: u32, b: u32, percent: u32) -> u32 {
    let channel = |shift: u32| {
        let x = (a >> shift) & 255;
        let y = (b >> shift) & 255;
        ((x * percent + y * (100 - percent)) / 100) << shift
    };
    channel(0) | channel(8) | channel(16)
}

fn normal(ink: u32, em: u32) -> CHARFORMAT2W {
    let mut style = CHARFORMAT2W::default();
    style.Base.dwMask = CFM_HIDDEN | CFM_BOLD | CFM_ITALIC | CFM_STRIKEOUT | CFM_UNDERLINE | CFM_UNDERLINETYPE;
    style.Base.dwMask |= CFM_COLOR | CFM_OFFSET;
    style.Base.crTextColor = COLORREF(ink);
    size(&mut style, (em * 15) as i32);
    face(&mut style, crate::fonts::body());
    style
}

/// Source's reset: effects and colour only, keeping Source's own font and size.
fn plain(ink: u32) -> CHARFORMAT2W {
    let mut style = CHARFORMAT2W::default();
    style.Base.dwMask = CFM_HIDDEN | CFM_BOLD | CFM_ITALIC | CFM_STRIKEOUT | CFM_UNDERLINE | CFM_UNDERLINETYPE | CFM_COLOR | CFM_OFFSET;
    style.Base.crTextColor = COLORREF(ink);
    style
}

/// Source's colouring: weight, slant and the accent, never another face or size,
/// so the text stays on the editor's grid while typing.
fn source_span(kind: LiveStyle, accent: u32) -> Option<CHARFORMAT2W> {
    let mut style = CHARFORMAT2W::default();
    match kind {
        LiveStyle::Heading(_) | LiveStyle::CalloutTitle => {
            style.Base.dwMask = CFM_BOLD | CFM_COLOR;
            style.Base.dwEffects = CFE_BOLD;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Bold => {
            style.Base.dwMask = CFM_BOLD;
            style.Base.dwEffects = CFE_BOLD;
        }
        LiveStyle::Italic => {
            style.Base.dwMask = CFM_ITALIC;
            style.Base.dwEffects = CFE_ITALIC;
        }
        LiveStyle::Strike => {
            style.Base.dwMask = CFM_STRIKEOUT;
            style.Base.dwEffects = CFE_STRIKEOUT;
        }
        LiveStyle::Math | LiveStyle::MathCommand => {
            style.Base.dwMask = CFM_COLOR;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Link => {
            style.Base.dwMask = CFM_UNDERLINE | CFM_COLOR;
            style.Base.dwEffects = CFE_UNDERLINE;
            style.Base.crTextColor = COLORREF(accent);
        }
        _ => return None,
    }
    Some(style)
}

fn format_span(kind: LiveStyle, accent: u32, em: u32, quiet: u32) -> Option<CHARFORMAT2W> {
    let mut style = CHARFORMAT2W::default();
    match kind {
        // GTK's properties: smaller, monospaced and quiet, as Read's card.
        LiveStyle::Properties => {
            face(&mut style, "JetBrains Mono");
            size(&mut style, (0.8 * em as f32 * 15.0).round() as i32);
            style.Base.dwMask |= CFM_COLOR;
            style.Base.crTextColor = COLORREF(quiet);
        }
        LiveStyle::Heading(level) => {
            let index = usize::from(level.saturating_sub(1).min(5));
            strong_face(
                &mut style,
                if index == 0 {
                    "Super MD Manrope 800"
                } else {
                    "Super MD Manrope 700"
                },
            );
            size(
                &mut style,
                ([2.0, 1.5, 1.17, 1.0, 0.83, 0.67][index] * em as f32 * 15.0).round() as i32,
            );
        }
        LiveStyle::Bold => strong_face(&mut style, "Super MD Manrope 700"),
        LiveStyle::CalloutTitle => {
            strong_face(&mut style, "Super MD Manrope 800");
            size(&mut style, (0.89 * em as f32 * 15.0).round() as i32);
            style.Base.dwMask |= CFM_COLOR;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Italic => {
            style.Base.dwMask = CFM_ITALIC;
            style.Base.dwEffects = CFE_ITALIC;
        }
        LiveStyle::Strike => {
            style.Base.dwMask = CFM_STRIKEOUT;
            style.Base.dwEffects = CFE_STRIKEOUT;
        }
        LiveStyle::Code | LiveStyle::Math | LiveStyle::MathCommand => {
            face(&mut style, "JetBrains Mono")
        }
        LiveStyle::Link => {
            style.Base.dwMask = CFM_UNDERLINE | CFM_COLOR;
            style.Base.dwEffects = CFE_UNDERLINE;
            style.Base.crTextColor = COLORREF(accent);
        }
        LiveStyle::Blank => size(&mut style, 140),
        _ => return None,
    }
    Some(style)
}

fn callout_accent(kind: &str, fallback: u32, ink: u32) -> u32 {
    use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
    let channels = |rgb: u32| (rgb & 255) + ((rgb >> 8) & 255) + ((rgb >> 16) & 255);
    let channel = |shift: u32| ((fallback >> shift) & 255_u32) as f32 / 255.0;
    let accent = crate::callout::accent(
        kind,
        channels(ink) < 382,
        D2D1_COLOR_F {
            r: channel(0),
            g: channel(8),
            b: channel(16),
            a: 1.0,
        },
    );
    let scaled = |value: f32| (value * 255.0).round() as u32;
    scaled(accent.r) | scaled(accent.g) << 8 | scaled(accent.b) << 16
}

fn size(style: &mut CHARFORMAT2W, twips: i32) {
    style.Base.dwMask |= CFM_SIZE;
    style.Base.yHeight = twips;
}

/// A bold Manrope cut, or the imported reading font in bold.
fn strong_face(style: &mut CHARFORMAT2W, manrope: &str) {
    match crate::fonts::custom() {
        Some((family, _, _)) => {
            face(style, family);
            style.Base.dwMask |= CFM_BOLD;
            style.Base.dwEffects |= CFE_BOLD;
        }
        None => face(style, manrope),
    }
}

fn face(style: &mut CHARFORMAT2W, name: &str) {
    style.Base.dwMask |= CFM_FACE;
    for (dest, src) in style.Base.szFaceName.iter_mut().zip(name.encode_utf16()) {
        *dest = src;
    }
}

unsafe fn apply(edit: HWND, range: &Range<i32>, mut style: CHARFORMAT2W) {
    if range.is_empty() {
        return;
    }
    style.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
    SendMessageW(edit, EM_SETSEL, range.start as usize, range.end as isize);
    SendMessageW(
        edit,
        EM_SETCHARFORMAT,
        SCF_SELECTION as usize,
        (&style as *const CHARFORMAT2W) as isize,
    );
}

unsafe fn document(edit: HWND) -> Option<ITextDocument> {
    let mut raw: *mut c_void = null_mut();
    SendMessageW(
        edit,
        EM_GETOLEINTERFACE,
        0,
        (&mut raw as *mut *mut c_void) as isize,
    );
    if raw.is_null() {
        return None;
    }
    IUnknown::from_raw(raw).cast().ok()
}

unsafe fn batch(edit: HWND, changes: impl FnOnce()) -> Option<()> {
    let doc = document(edit)?;
    doc.Undo(tomSuspend.0).ok()?;
    let mut start = 0u32;
    let mut end = 0u32;
    let mut scroll = POINT::default();
    SendMessageW(
        edit,
        EM_GETSEL,
        (&mut start as *mut u32) as usize,
        (&mut end as *mut u32) as isize,
    );
    SendMessageW(
        edit,
        EM_GETSCROLLPOS,
        0,
        (&mut scroll as *mut POINT) as isize,
    );
    SendMessageW(edit, WM_SETREDRAW, 0, 0);
    let frozen = doc.Freeze().is_ok();
    changes();
    SendMessageW(edit, EM_SETSEL, start as usize, end as isize);
    if frozen {
        let _ = doc.Unfreeze();
    }
    SendMessageW(edit, EM_SETSCROLLPOS, 0, (&scroll as *const POINT) as isize);
    SendMessageW(edit, WM_SETREDRAW, 1, 0);
    let _ = doc.Undo(tomResume.0);
    InvalidateRect(edit, std::ptr::null(), 0);
    Some(())
}

unsafe fn show_marker(edit: HWND, marker: &Range<i32>, active: &Range<i32>) {
    let mut style = CHARFORMAT2W::default();
    style.Base.dwMask = CFM_HIDDEN;
    if !overlaps(marker, active) {
        style.Base.dwEffects = CFE_HIDDEN;
    }
    apply(edit, marker, style);
}

fn overlaps(a: &Range<i32>, b: &Range<i32>) -> bool {
    a.start < b.end && b.start < a.end
}

fn edited_offsets(text: &str) -> Vec<i32> {
    let mut offsets = vec![0; text.len() + 1];
    let mut offset = 0;
    for (byte, ch) in text.char_indices() {
        offsets[byte] = offset;
        offset += ch.len_utf16() as i32;
    }
    offsets[text.len()] = offset;
    offsets
}

fn caret_line(starts: &[i32], end: i32, caret: i32) -> Range<i32> {
    let line = starts
        .partition_point(|start| *start <= caret)
        .saturating_sub(1);
    starts[line]
        ..starts
            .get(line + 1)
            .copied()
            .unwrap_or_else(|| end.saturating_add(1))
}

/// Settings › Writing › Grammar check: GTK's English checks, repeated words
/// and a/an by sound, marked with a wavy underline.
pub static GRAMMAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn grammar_ranges(text: &str, skip: &[Range<usize>]) -> Vec<Range<usize>> {
    static WORD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let word = WORD.get_or_init(|| regex::Regex::new(r"[\p{L}][\p{L}\p{M}'’]*").unwrap());
    let mut found = Vec::new();
    let mut previous: Option<(String, usize)> = None;
    let mut zone = 0;
    for hit in word.find_iter(text) {
        let range = hit.range();
        while zone < skip.len() && skip[zone].end <= range.start {
            zone += 1;
        }
        if skip.get(zone).is_some_and(|area| area.start <= range.start) {
            previous = None;
            continue;
        }
        let token = text[range.clone()].trim_end_matches(['\'', '’']);
        if let Some((last, end)) = &previous {
            let gap = &text[*end..range.start];
            if gap.chars().all(|c| c == ' ' || c == '\t') {
                if last.eq_ignore_ascii_case(token) && token.chars().count() > 1 {
                    found.push(range.start..range.start + token.len());
                }
                if last.eq_ignore_ascii_case("a") || last.eq_ignore_ascii_case("an") {
                    let lower = token.to_ascii_lowercase();
                    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| lower.starts_with(prefix));
                    let vowel_sound = if lower.starts_with(['a', 'e', 'i', 'o', 'u']) {
                        !starts(&["one", "once", "uni", "use", "usu", "uti", "eu", "ewe", "ubiq", "uran", "uro"])
                    } else {
                        starts(&["hour", "honest", "honor", "honour", "heir"])
                    };
                    let wrong = if last.eq_ignore_ascii_case("a") { vowel_sound } else { !vowel_sound };
                    if wrong && token.chars().count() > 1 {
                        found.push(*end - last.len()..*end);
                    }
                }
            }
        }
        previous = Some((token.to_owned(), range.start + token.len()));
    }
    found.sort_by_key(|range| range.start);
    found
}
