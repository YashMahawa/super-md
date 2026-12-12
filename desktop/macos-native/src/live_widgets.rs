//! Live mode's block widgets, as GTK's projection shows them: a display
//! formula, a table, a picture or a figure is drawn as Read draws it while
//! the caret is elsewhere, and turns back into its Markdown when the caret
//! enters it (a click on the widget puts the caret there).
//!
//! The text storage stays the note's own Markdown, so editing, undo and
//! saving are untouched: the layout manager's delegate hides a block's
//! characters (null glyphs, newlines that do not advance) and makes its
//! first character one control glyph as big as the widget, and a view that
//! lets clicks through draws the widget over that space.

use std::cell::RefCell;
use std::collections::HashMap;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSAttributedStringNSExtendedStringDrawing;
use objc2_app_kit::{
    NSControlCharacterAction, NSFont, NSGlyphProperty, NSImage, NSLayoutManager, NSLayoutManagerDelegate,
    NSStringDrawingOptions, NSTextContainer, NSTextView, NSView,
};
use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSUInteger};

/// One block shown as its widget: UTF-16 bounds in the storage.
#[derive(Clone)]
struct Hidden {
    start: usize,
    end: usize,
    size: NSSize,
    image: Retained<NSImage>,
    /// An inline formula: how far it reaches below the baseline.
    rise: Option<f64>,
}

type Rendered = (Retained<NSImage>, NSSize, Option<f64>);

pub struct Ivars {
    hidden: RefCell<Vec<Hidden>>,
    views: RefCell<Vec<Retained<Widget>>>,
    /// Rendered widgets by their Markdown, for the width and look in use.
    cache: RefCell<HashMap<String, Rendered>>,
    cache_key: RefCell<String>,
    /// The view the widgets sit in, and whether a move is already queued.
    text: RefCell<Option<Retained<NSTextView>>>,
    queued: std::cell::Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct Widgets;

    unsafe impl NSObjectProtocol for Widgets {}
    unsafe impl NSLayoutManagerDelegate for Widgets {}

    impl Widgets {
        #[unsafe(method(layoutManager:shouldGenerateGlyphs:properties:characterIndexes:font:forGlyphRange:))]
        unsafe fn generate(
            &self,
            layout: &NSLayoutManager,
            glyphs: *const u16,
            props: *const NSGlyphProperty,
            chars: *const NSUInteger,
            font: &NSFont,
            range: NSRange,
        ) -> NSUInteger {
            let hidden = self.ivars().hidden.borrow();
            if hidden.is_empty() || range.length == 0 {
                return 0;
            }
            let count = range.length;
            let indexes = unsafe { std::slice::from_raw_parts(chars, count) };
            let original = unsafe { std::slice::from_raw_parts(props, count) };
            let mut changed: Option<Vec<NSGlyphProperty>> = None;
            for (at, &index) in indexes.iter().enumerate() {
                let Some(block) = holding(&hidden, index) else { continue };
                let property = if index == block.start {
                    NSGlyphProperty::ControlCharacter
                } else if original[at].contains(NSGlyphProperty::ControlCharacter) {
                    // A newline inside: kept a control, it stops advancing.
                    original[at]
                } else {
                    NSGlyphProperty::Null
                };
                changed.get_or_insert_with(|| original.to_vec())[at] = property;
            }
            let Some(changed) = changed else { return 0 };
            let _: () = unsafe {
                msg_send![
                    layout,
                    setGlyphs: glyphs,
                    properties: changed.as_ptr(),
                    characterIndexes: chars,
                    font: font,
                    forGlyphRange: range
                ]
            };
            count
        }

        #[unsafe(method(layoutManager:shouldUseAction:forControlCharacterAtIndex:))]
        fn action(&self, _layout: &NSLayoutManager, action: NSControlCharacterAction, index: NSUInteger) -> NSControlCharacterAction {
            let hidden = self.ivars().hidden.borrow();
            match holding(&hidden, index) {
                Some(block) if index == block.start => NSControlCharacterAction::Whitespace,
                Some(_) => NSControlCharacterAction::ZeroAdvancement,
                None => action,
            }
        }

        /// Text above a widget can move after it was placed (a margin, a
        /// picture that arrived): it follows once layout settles.
        #[unsafe(method(layoutManager:didCompleteLayoutForTextContainer:atEnd:))]
        fn did_complete_layout(&self, _layout: &NSLayoutManager, _container: Option<&NSTextContainer>, _at_end: bool) {
            self.queue();
        }

        /// A widget's line is as tall as the widget, so the text after it
        /// starts below it.
        #[unsafe(method(layoutManager:shouldSetLineFragmentRect:lineFragmentUsedRect:baselineOffset:inTextContainer:forGlyphRange:))]
        unsafe fn line_fragment(
            &self,
            layout: &NSLayoutManager,
            rect: *mut NSRect,
            used: *mut NSRect,
            baseline: *mut f64,
            _container: &NSTextContainer,
            glyphs: NSRange,
        ) -> Bool {
            let hidden = self.ivars().hidden.borrow();
            if hidden.is_empty() || glyphs.length == 0 {
                return Bool::NO;
            }
            let first = layout.characterIndexForGlyphAtIndex(glyphs.location);
            let last = layout.characterIndexForGlyphAtIndex(glyphs.location + glyphs.length - 1);
            let Some(height) = hidden.iter().filter(|block| block.start >= first && block.start <= last).map(|block| block.size.height).reduce(f64::max) else {
                // A block's later lines fold away under its widget, as
                // GTK's hidden text does, leaving no gap below it.
                if holding(&hidden, first).is_some_and(|block| first > block.start) {
                    unsafe {
                        (*rect).size.height = 0.0;
                        (*used).size.height = 0.0;
                        *baseline = 0.0;
                    }
                    return Bool::YES;
                }
                return Bool::NO;
            };
            unsafe {
                let (rect, used, baseline) = (&mut *rect, &mut *used, &mut *baseline);
                if rect.size.height >= height {
                    return Bool::NO;
                }
                let grow = height - rect.size.height;
                rect.size.height = height;
                used.size.height += grow;
                *baseline += grow;
            }
            Bool::YES
        }

        #[unsafe(method(layoutManager:boundingBoxForControlGlyphAtIndex:forTextContainer:proposedLineFragment:glyphPosition:characterIndex:))]
        fn bounding_box(
            &self,
            _layout: &NSLayoutManager,
            _glyph: NSUInteger,
            _container: &NSTextContainer,
            proposed: NSRect,
            _position: NSPoint,
            index: NSUInteger,
        ) -> NSRect {
            let hidden = self.ivars().hidden.borrow();
            match holding(&hidden, index).filter(|block| block.start == index) {
                // As wide as the widget; its line grows to its height.
                Some(block) => NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(block.size.width.min(proposed.size.width), 1.0)),
                None => NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
            }
        }
    }
);

define_class!(
    /// Draws one widget; clicks go through to the text under it.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<Retained<NSImage>>>]
    pub struct Widget;

    impl Widget {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<objc2::rc::Retained<objc2_foundation::NSString>> {
            Some(objc2::Message::retain(unsafe { objc2_app_kit::NSAccessibilityImageRole }))
        }

        /// A formula's TeX, a picture's alt text (`page_focus::widget_name`).
        #[unsafe(method_id(accessibilityLabel))]
        fn accessibility_label(&self) -> Option<objc2::rc::Retained<objc2_foundation::NSString>> {
            self.ivars().borrow().as_ref().and_then(|image| image.accessibilityDescription())
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            if let Some(image) = self.ivars().borrow().as_ref() {
                image.drawInRect(self.bounds());
            }
        }
    }
);

impl Widget {
    fn new(mtm: MainThreadMarker, frame: NSRect, image: &NSImage) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(Some(image.retain())));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

use objc2::Message;

/// UTF-16 offset of every character boundary of `source`.
fn utf16_offsets(source: &str) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(source.len() + 1);
    let mut at = 0;
    for ch in source.chars() {
        offsets.push(at);
        at += ch.len_utf16();
    }
    offsets.push(at);
    offsets
}

/// The blocks Live shows as widgets: display formulas, tables, pictures on
/// their own line and figures, as (character range, Markdown). Inline
/// formulas and step decks stay text.
pub fn blocks(source: &str) -> Vec<(std::ops::Range<usize>, String, Option<String>)> {
    let chars: Vec<char> = source.chars().collect();
    // `<img>` tags too, as GTK's Live shows them.
    smd_document::live_elements_html(source)
        .into_iter()
        .filter(|(_, element)| !matches!(element, smd_document::LiveElement::Steps(_)))
        .filter(|(_, element)| element.display() || matches!(element, smd_document::LiveElement::Formula(_)))
        .filter_map(|(range, element)| {
            // An inline formula: its TeX, drawn on the line as Read draws it.
            let inline = match &element {
                smd_document::LiveElement::Formula(formula) if !formula.display => Some(formula.tex.to_string()),
                _ => None,
            };
            let (mut start, mut end) = (usize::try_from(range.start).ok()?, usize::try_from(range.end).ok()?.min(chars.len()));
            while end > start && matches!(chars[end - 1], '\n' | '\r') {
                end -= 1;
            }
            while start < end && chars[start].is_whitespace() {
                start += 1;
            }
            // In a quote or callout the block's later lines carry the
            // quote's `>` markers; drawn without them, as Read sees it.
            let line_start = chars[..start].iter().rposition(|ch| *ch == '\n').map_or(0, |at| at + 1);
            let lead = &chars[line_start..start];
            let depth = if lead.iter().all(|ch| *ch == '>' || ch.is_whitespace()) { lead.iter().filter(|ch| **ch == '>').count() } else { 0 };
            let markdown: String = chars[start..end].iter().collect();
            (end > start).then(|| (start..end, unquote(&markdown, depth), inline))
        })
        .collect()
}

/// `markdown`'s lines after the first without `depth` quote markers.
fn unquote(markdown: &str, depth: usize) -> String {
    if depth == 0 {
        return markdown.to_owned();
    }
    let mut lines = markdown.split('\n');
    let mut out = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        let mut rest = line;
        for _ in 0..depth {
            let trimmed = rest.trim_start_matches([' ', '\t']);
            let Some(after) = trimmed.strip_prefix('>') else { break };
            rest = after.strip_prefix(' ').unwrap_or(after);
        }
        out.push('\n');
        out.push_str(rest);
    }
    out
}

fn options() -> NSStringDrawingOptions {
    NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::UsesFontLeading
}

/// The hidden block holding character `index` (blocks are in order).
fn holding(hidden: &[Hidden], index: usize) -> Option<&Hidden> {
    let after = hidden.partition_point(|block| block.start <= index);
    after.checked_sub(1).map(|at| &hidden[at]).filter(|block| index < block.end)
}

/// An inline formula as Read draws it: its picture, size and descent.
fn inline_formula(image: &smd_document::FormulaImage, page: &crate::style::Page) -> Option<Rendered> {
    let drawn = crate::math::attachment(image, crate::style::body(), page.scale, page.ink.text_rgb)?;
    let value = unsafe { drawn.attribute_atIndex_effectiveRange(objc2_app_kit::NSAttachmentAttributeName, 0, std::ptr::null_mut()) }?;
    let attachment = value.downcast::<objc2_app_kit::NSTextAttachment>().ok()?;
    let picture = attachment.image()?;
    let bounds = attachment.bounds();
    Some((picture, bounds.size, Some(-bounds.origin.y)))
}

/// A block drawn as Read draws it, `width` wide.
fn render(markdown: &str, page: &crate::style::Page) -> Option<(Retained<NSImage>, NSSize)> {
    let content = crate::style::read(markdown, page);
    if content.length() == 0 {
        return None;
    }
    let used = content.boundingRectWithSize_options_context(NSSize::new(page.width, 1.0e6), options(), None);
    let size = NSSize::new(page.width, used.size.height.ceil().max(1.0));
    let handler = RcBlock::new(move |rect: NSRect| -> Bool {
        content.drawWithRect_options_context(rect, options(), None);
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(size, true, &handler);
    Some((image, size))
}

impl Widgets {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            hidden: RefCell::new(Vec::new()),
            views: RefCell::new(Vec::new()),
            cache: RefCell::new(HashMap::new()),
            cache_key: RefCell::new(String::new()),
            text: RefCell::new(None),
            queued: std::cell::Cell::new(false),
        });
        unsafe { msg_send![super(this), init] }
    }

    /// Become `text`'s layout delegate.
    pub fn attach(&self, text: &NSTextView) {
        if let Some(layout) = unsafe { text.layoutManager() } {
            layout.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        *self.ivars().text.borrow_mut() = Some(text.retain());
    }

    /// Show every block the caret is not in as its widget. `look` names the
    /// width and colours, so a change draws the widgets again.
    pub fn update(&self, text: &NSTextView, source: &str, page: &crate::style::Page, look: &str) {
        if *self.ivars().cache_key.borrow() != look {
            self.ivars().cache.borrow_mut().clear();
            *self.ivars().cache_key.borrow_mut() = look.to_owned();
        }
        let offsets = utf16_offsets(source);
        let selection = text.selectedRange();
        let (from, to) = (selection.location, selection.location + selection.length);
        let mut hidden = Vec::new();
        let mut used = HashMap::new();
        let shown: Vec<_> = blocks(source)
            .into_iter()
            .map(|(range, markdown, inline)| (offsets[range.start], offsets[range.end], markdown, inline))
            // The caret on the block, at either end included, shows its text.
            .filter(|(start, end, ..)| !(from <= *end && to >= *start))
            .collect();
        // Inline formulas not drawn yet, typeset in one engine pass.
        let fresh: Vec<String> = {
            let cache = self.ivars().cache.borrow();
            let mut fresh: Vec<String> = shown.iter().filter(|(_, _, markdown, inline)| inline.is_some() && !cache.contains_key(markdown)).filter_map(|(.., inline)| inline.clone()).collect();
            fresh.dedup();
            fresh
        };
        let mut typeset: HashMap<String, Rendered> = HashMap::new();
        if !fresh.is_empty() {
            let snippets: Vec<smd_document::MathSnippet> = fresh.iter().map(|tex| smd_document::MathSnippet { tex: tex.as_str().into(), display: false }).collect();
            for (tex, image) in fresh.iter().zip(crate::math::typeset(&snippets)) {
                if let Some(drawn) = image.and_then(|image| inline_formula(&image, page)) {
                    typeset.insert(tex.clone(), drawn);
                }
            }
        }
        for (start, end, markdown, inline) in shown {
            let cached = self.ivars().cache.borrow().get(&markdown).cloned();
            let drawn = match &inline {
                Some(tex) => cached.or_else(|| typeset.get(tex).cloned()),
                None => cached.or_else(|| render(&markdown, page).map(|(image, size)| (image, size, None))),
            };
            let Some((image, size, rise)) = drawn else { continue };
            // VoiceOver names the widget by what it shows (`page_focus`).
            image.setAccessibilityDescription(Some(&objc2_foundation::NSString::from_str(&crate::page_focus::widget_name(&markdown, inline.as_deref()))));
            used.insert(markdown, (image.clone(), size, rise));
            hidden.push(Hidden { start, end, size, image, rise });
        }
        hidden.sort_by_key(|block| block.start);
        *self.ivars().cache.borrow_mut() = used;
        let same = {
            let old = self.ivars().hidden.borrow();
            old.len() == hidden.len() && old.iter().zip(&hidden).all(|(a, b)| a.start == b.start && a.end == b.end && a.size.height == b.size.height)
        };
        *self.ivars().hidden.borrow_mut() = hidden;
        if !same {
            self.invalidate(text);
        }
        self.place(text);
    }

    /// Back to plain text (leaving Live).
    pub fn clear(&self, text: &NSTextView) {
        let had = !self.ivars().hidden.borrow().is_empty();
        self.ivars().hidden.borrow_mut().clear();
        for view in self.ivars().views.borrow_mut().drain(..) {
            view.removeFromSuperview();
        }
        if had {
            self.invalidate(text);
        }
    }

    fn invalidate(&self, text: &NSTextView) {
        let Some(layout) = (unsafe { text.layoutManager() }) else { return };
        let length = text.string().length();
        let all = NSRange::new(0, length);
        unsafe {
            layout.invalidateGlyphsForCharacterRange_changeInLength_actualCharacterRange(all, 0, std::ptr::null_mut());
            layout.invalidateLayoutForCharacterRange_actualCharacterRange(all, std::ptr::null_mut());
        }
    }

    /// Reposition once the current event is done.
    fn queue(&self) {
        if self.ivars().views.borrow().is_empty() || self.ivars().queued.replace(true) {
            return;
        }
        let this = self.retain();
        let block = RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            this.ivars().queued.set(false);
            this.reposition();
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.0, false, &block) };
    }

    /// Move the views to where their lines are now (no new layout).
    fn reposition(&self) {
        let Some(text) = self.ivars().text.borrow().clone() else { return };
        let (Some(layout), Some(container)) = (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        let hidden = self.ivars().hidden.borrow();
        let views = self.ivars().views.borrow();
        if hidden.len() != views.len() {
            return;
        }
        let origin = text.textContainerOrigin();
        let length = text.string().length();
        for (block, view) in hidden.iter().zip(views.iter()) {
            if block.start >= length {
                continue;
            }
            let glyph = layout.glyphIndexForCharacterAtIndex(block.start);
            let rect = unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph, std::ptr::null_mut()) };
            let frame = frame(rect, origin, &container, block, &layout, glyph);
            if frame != view.frame() {
                view.setFrame(frame);
            }
        }
    }

    /// Put each widget's view over the space its block keeps.
    pub fn place(&self, text: &NSTextView) {
        for view in self.ivars().views.borrow_mut().drain(..) {
            view.removeFromSuperview();
        }
        let (Some(layout), Some(container)) = (unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else { return };
        let hidden = self.ivars().hidden.borrow();
        if hidden.is_empty() {
            return;
        }
        layout.ensureLayoutForTextContainer(&container);
        let origin = text.textContainerOrigin();
        let mtm = MainThreadMarker::from(self);
        let mut views = self.ivars().views.borrow_mut();
        for block in hidden.iter() {
            let glyph = layout.glyphIndexForCharacterAtIndex(block.start);
            // The top of the widget's line (grown to the widget's height).
            let rect = unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph, std::ptr::null_mut()) };
            let frame = frame(rect, origin, &container, block, &layout, glyph);
            if std::env::var_os("REZE_WIDGET_LOG").is_some() {
                let before = if glyph > 0 { unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph - 1, std::ptr::null_mut()) } } else { rect };
                eprintln!("widget start={} end={} size={:?} line={:?} before={:?} frame={:?}", block.start, block.end, (block.size.width, block.size.height), rect, before, frame);
            }
            let view = Widget::new(mtm, frame, &block.image);
            text.addSubview(&view);
            views.push(view);
        }
        drop(views);
        drop(hidden);
        // Margins set later in this event move the text; follow them.
        self.queue();
    }
}

/// A widget's frame in the text view: at the foot of its line; an inline
/// formula where its glyph is, on the baseline.
fn frame(line: NSRect, origin: NSPoint, container: &NSTextContainer, block: &Hidden, layout: &NSLayoutManager, glyph: NSUInteger) -> NSRect {
    if let Some(rise) = block.rise {
        let at = layout.locationForGlyphAtIndex(glyph);
        return NSRect::new(
            NSPoint::new(line.origin.x + at.x + origin.x, line.origin.y + at.y - (block.size.height - rise) + origin.y),
            block.size,
        );
    }
    NSRect::new(
        NSPoint::new(line.origin.x + container.lineFragmentPadding() + origin.x, line.origin.y + line.size.height - block.size.height + origin.y),
        NSSize::new(block.size.width.min(container.size().width), block.size.height),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn blocks_take_inline_maths_and_trim_lines() {
        let note = "Text $x$ here.\n\n$$\na^2\n$$\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let blocks = super::blocks(note);
        assert!(blocks.iter().all(|(_, markdown, _)| !markdown.ends_with('\n')));
        assert!(blocks.iter().any(|(_, markdown, inline)| markdown == "$x$" && inline.as_deref() == Some("x")));
        assert!(blocks.iter().any(|(_, markdown, inline)| markdown.starts_with("$$") && inline.is_none()));
        assert!(blocks.iter().any(|(_, markdown, _)| markdown.starts_with("| a")));
    }

    #[test]
    fn blocks_in_callouts_lose_their_quote_markers() {
        let note = "> [!note] Title\n> $$\n> \\omega = 1\n> $$\n";
        let blocks = super::blocks(note);
        assert!(blocks.iter().any(|(_, markdown, _)| markdown == "$$\n\\omega = 1\n$$"), "{blocks:?}");
    }
}
