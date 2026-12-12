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
//!
//! A long note stays quick (`live_plan` keeps the bookkeeping): the note
//! is parsed only when it changed, and while typing its blocks just move
//! with the edit until a pause; widgets are drawn through `pictures` (the
//! drawing thread) within a small budget per update, those on screen
//! first; only the widgets that came, went or changed size are laid out
//! again; and views exist only for widgets near the screen.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSAttributedStringNSExtendedStringDrawing;
use objc2_foundation::NSString;
use objc2_app_kit::{
    NSControlCharacterAction, NSFont, NSGlyphProperty, NSImage, NSLayoutManager, NSLayoutManagerDelegate,
    NSStringDrawingOptions, NSTextContainer, NSTextView, NSView,
};
use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSUInteger};
use objc2::Message;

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

/// A widget drawn for one look: its picture, size, an inline formula's
/// descent, the width it was drawn for, and whether it is final (no
/// picture inside it still drawing; else `landed` says when it was made).
#[derive(Clone)]
struct Drawn {
    image: Retained<NSImage>,
    size: NSSize,
    rise: Option<f64>,
    width: f64,
    done: bool,
    landed: u64,
}

impl Drawn {
    /// As shown at `width`: a block drawn at another width stretched to it
    /// (an old drawing shown while the new one draws).
    fn at(&self, width: f64) -> NSSize {
        if self.rise.is_some() || (self.width - width).abs() < 0.5 || self.width <= 0.0 {
            return self.size;
        }
        NSSize::new(width, (self.size.height * width / self.width).ceil().max(1.0))
    }
}

/// Main-thread time one update may spend drawing widgets.
const BUDGET: Duration = Duration::from_millis(12);
/// How long typing pauses before the note is parsed again.
const PAUSE: f64 = 0.4;
/// An edit bigger than this (UTF-16 units) parses the note at once.
const BIG_EDIT: usize = 256;

pub struct Ivars {
    /// The note's blocks, in the text as last seen (`parsed`).
    blocks: RefCell<Vec<crate::live_plan::Block>>,
    parsed: RefCell<String>,
    ever_parsed: Cell<bool>,
    /// Blocks were moved by edits, not parsed; a reparse is queued.
    stale: Cell<bool>,
    reparse_due: Cell<bool>,
    generation: Cell<u64>,
    hidden: RefCell<Vec<Hidden>>,
    /// Syntax hidden off the caret's line (bullets drawn), and that line.
    marks: RefCell<Vec<crate::live_plan::Mark>>,
    caret_line: Cell<(usize, usize)>,
    /// Drawn widgets by their Markdown for the look in use (`None`: it
    /// does not draw), and those of the look before, shown while redrawn.
    cache: RefCell<HashMap<Rc<str>, Option<Drawn>>>,
    previous: RefCell<HashMap<Rc<str>, Option<Drawn>>>,
    cache_key: RefCell<String>,
    /// Widgets still to draw (over the budget, or waiting for pictures).
    pending: Cell<usize>,
    /// Views reused for the widgets near the screen, and the hidden
    /// block each one in use shows.
    views: RefCell<Vec<Retained<Widget>>>,
    /// The view the widgets sit in, and whether a move is already queued.
    text: RefCell<Option<Retained<NSTextView>>>,
    queued: Cell<bool>,
    /// Runs the owner's update again (a pause in typing).
    refresh: RefCell<Option<Box<dyn Fn()>>>,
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
            let marks = self.ivars().marks.borrow();
            if (hidden.is_empty() && marks.is_empty()) || range.length == 0 {
                return 0;
            }
            let (line_start, line_end) = self.ivars().caret_line.get();
            let count = range.length;
            let indexes = unsafe { std::slice::from_raw_parts(chars, count) };
            let original = unsafe { std::slice::from_raw_parts(props, count) };
            let mut changed: Option<Vec<NSGlyphProperty>> = None;
            let mut swapped: Option<Vec<u16>> = None;
            for (at, &index) in indexes.iter().enumerate() {
                if let Some(block) = holding(&hidden, index) {
                    let property = if index == block.start {
                        NSGlyphProperty::ControlCharacter
                    } else if original[at].contains(NSGlyphProperty::ControlCharacter) {
                        // A newline inside: kept a control, it stops advancing.
                        original[at]
                    } else {
                        NSGlyphProperty::Null
                    };
                    changed.get_or_insert_with(|| original.to_vec())[at] = property;
                    continue;
                }
                // The caret's line shows its syntax.
                if index >= line_start && index < line_end {
                    continue;
                }
                let Some(mark) = crate::live_plan::mark_at(&marks, index) else { continue };
                if mark.bullet {
                    let bullet = font.glyphWithName(&NSString::from_str("bullet"));
                    if let Ok(bullet) = u16::try_from(bullet) {
                        if bullet != 0 {
                            swapped.get_or_insert_with(|| unsafe { std::slice::from_raw_parts(glyphs, count) }.to_vec())[at] = bullet;
                            changed.get_or_insert_with(|| original.to_vec());
                        }
                    }
                } else if !original[at].contains(NSGlyphProperty::ControlCharacter) {
                    changed.get_or_insert_with(|| original.to_vec())[at] = NSGlyphProperty::Null;
                }
            }
            let Some(changed) = changed else { return 0 };
            let glyphs = swapped.as_ref().map_or(glyphs, |swapped| swapped.as_ptr());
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
            let from = hidden.partition_point(|block| block.start < first);
            let Some(height) = hidden[from..].iter().take_while(|block| block.start <= last).map(|block| block.size.height).reduce(f64::max) else {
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

    /// Show `image` (redrawn only when it is another picture).
    fn show(&self, image: &Retained<NSImage>) {
        let same = self.ivars().borrow().as_ref().is_some_and(|had| std::ptr::eq(Retained::as_ptr(had), Retained::as_ptr(image)));
        if !same {
            *self.ivars().borrow_mut() = Some(image.clone());
            self.setNeedsDisplay(true);
        }
    }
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

/// Whether `piece` is a placeholder still waiting for its picture.
fn waiting(piece: &objc2_foundation::NSAttributedString) -> bool {
    let key = NSString::from_str(crate::pictures::SLOT);
    let length = piece.length();
    let mut at = 0;
    while at < length {
        let mut span = NSRange::new(0, 0);
        if unsafe { piece.attribute_atIndex_effectiveRange(&key, at, &mut span) }.is_some() {
            return true;
        }
        at = (span.location + span.length).max(at + 1);
    }
    false
}

/// An inline formula as Read draws it, through `pictures` (a placeholder,
/// not done, while the drawing thread typesets it).
fn inline_formula(tex: &str, page: &crate::style::Page, landed: u64) -> Option<Drawn> {
    let piece = crate::pictures::formula(tex, false, crate::style::body(), page.scale, page.ink.text_rgb)?;
    let value = unsafe { piece.attribute_atIndex_effectiveRange(objc2_app_kit::NSAttachmentAttributeName, 0, std::ptr::null_mut()) }?;
    let attachment = value.downcast::<objc2_app_kit::NSTextAttachment>().ok()?;
    let image = attachment.image()?;
    let bounds = attachment.bounds();
    Some(Drawn { image, size: bounds.size, rise: Some(-bounds.origin.y), width: page.width, done: !waiting(&piece), landed })
}

/// A block drawn as Read draws it, `width` wide; formulas and pictures not
/// drawn yet are placeholders of their size (not done).
fn render(markdown: &str, page: &crate::style::Page, landed: u64) -> Option<Drawn> {
    let content = crate::style::read(markdown, page);
    let done = crate::pictures::take_slots().slots.is_empty();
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
    Some(Drawn { image, size, rise: None, width: page.width, done, landed })
}

/// The characters `text` shows, a `margin` of screens above and below
/// included; `force` lays the text out that far if it is not yet.
fn visible_chars(text: &NSTextView, margin: f64, force: bool) -> Option<Range<usize>> {
    let (layout, container) = (unsafe { text.layoutManager() }?, unsafe { text.textContainer() }?);
    let mut rect = text.visibleRect();
    let height = rect.size.height;
    let origin = text.textContainerOrigin();
    rect.origin.y -= height * margin + origin.y;
    rect.origin.x -= origin.x;
    rect.size.height += 2.0 * height * margin;
    let glyphs = if force {
        layout.glyphRangeForBoundingRect_inTextContainer(rect, &container)
    } else {
        layout.glyphRangeForBoundingRectWithoutAdditionalLayout_inTextContainer(rect, &container)
    };
    if glyphs.length == 0 {
        return None;
    }
    let chars = unsafe { layout.characterRangeForGlyphRange_actualGlyphRange(glyphs, std::ptr::null_mut()) };
    Some(chars.location..chars.location + chars.length)
}

/// What should stay put while widgets come and go: the caret's line when
/// it is on screen, else the character at the top (none at the very top).
fn anchor(text: &NSTextView, caret: usize) -> Option<(usize, f64)> {
    let scroll = text.enclosingScrollView()?;
    let bounds = scroll.contentView().bounds();
    let top = bounds.origin.y;
    if let Some(y) = crate::split::y_of(text, caret) {
        if y >= top && y <= top + bounds.size.height {
            return Some((caret, y - top));
        }
    }
    if top <= 0.5 {
        return None;
    }
    let character = crate::split::top_character(text, top)?;
    Some((character, crate::split::y_of(text, character)? - top))
}

fn restore(text: &NSTextView, (character, below): (usize, f64)) {
    let (Some(scroll), Some(y)) = (text.enclosingScrollView(), crate::split::y_of(text, character)) else { return };
    let clip = scroll.contentView();
    let origin = clip.bounds().origin;
    let top = (y - below).max(0.0);
    if (top - origin.y).abs() >= 0.5 {
        clip.scrollToPoint(NSPoint::new(origin.x, top));
        scroll.reflectScrolledClipView(&clip);
    }
}

fn placed(hidden: &[Hidden]) -> Vec<crate::live_plan::Placed> {
    hidden.iter().map(|block| crate::live_plan::Placed { start: block.start, end: block.end, height: block.size.height }).collect()
}

impl Widgets {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            blocks: RefCell::new(Vec::new()),
            parsed: RefCell::new(String::new()),
            ever_parsed: Cell::new(false),
            stale: Cell::new(false),
            reparse_due: Cell::new(false),
            generation: Cell::new(0),
            hidden: RefCell::new(Vec::new()),
            marks: RefCell::new(Vec::new()),
            caret_line: Cell::new((0, 0)),
            cache: RefCell::new(HashMap::new()),
            previous: RefCell::new(HashMap::new()),
            cache_key: RefCell::new(String::new()),
            pending: Cell::new(0),
            views: RefCell::new(Vec::new()),
            text: RefCell::new(None),
            queued: Cell::new(false),
            refresh: RefCell::new(None),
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

    /// What runs the owner's update again (after a pause in typing).
    pub fn set_refresh(&self, refresh: Box<dyn Fn()>) {
        *self.ivars().refresh.borrow_mut() = Some(refresh);
    }

    /// Widgets still to draw: the owner keeps updating while there are.
    pub fn pending(&self) -> usize {
        self.ivars().pending.get()
    }

    /// The view scrolled: views follow to what is near the screen now.
    pub fn scrolled(&self) {
        self.queue();
    }

    /// The note's blocks for `source`: parsed when it changed a lot or
    /// typing paused, else moved by the edit. Returns the old widgets in
    /// the new text and the ranges of those the edit took away.
    fn follow(&self, source: &str) -> (Vec<crate::live_plan::Placed>, Vec<Range<usize>>) {
        use crate::live_plan::{edit_between, marks, marks_changed, shift, shift_marks, shift_placed, to_utf16};
        let ivars = self.ivars();
        let mut old = placed(&ivars.hidden.borrow());
        let mut dropped = Vec::new();
        let mut parse = !ivars.ever_parsed.get() || (ivars.stale.get() && ivars.reparse_due.get());
        let edit = {
            let parsed = ivars.parsed.borrow();
            if parsed.as_str() == source { None } else { edit_between(&parsed, source) }
        };
        if let Some(edit) = edit {
            let (kept, gone) = shift_placed(&old, &edit);
            old = kept;
            dropped = gone;
            if edit.size() > BIG_EDIT || ivars.reparse_due.get() {
                parse = true;
            } else if !parse {
                let moved = shift(&ivars.blocks.borrow(), &edit);
                *ivars.blocks.borrow_mut() = moved;
                let moved = shift_marks(&ivars.marks.borrow(), &edit);
                *ivars.marks.borrow_mut() = moved;
                ivars.stale.set(true);
                self.reparse_later();
            }
            *ivars.parsed.borrow_mut() = source.to_owned();
        }
        if parse {
            let _span = crate::perf::span("widgets-parse");
            *ivars.blocks.borrow_mut() = to_utf16(source, blocks(source));
            // Marks the edit moved compare in the new text; the edit's own
            // span is laid out again by the text system.
            let old_marks = match edit {
                Some(edit) => shift_marks(&ivars.marks.borrow(), &edit),
                None => ivars.marks.borrow().clone(),
            };
            let new_marks = marks(source);
            dropped.extend(marks_changed(&old_marks, &new_marks));
            *ivars.marks.borrow_mut() = new_marks;
            *ivars.parsed.borrow_mut() = source.to_owned();
            ivars.ever_parsed.set(true);
            ivars.stale.set(false);
            ivars.reparse_due.set(false);
        }
        (old, dropped)
    }

    /// Parse again once typing has paused.
    fn reparse_later(&self) {
        let generation = self.ivars().generation.get() + 1;
        self.ivars().generation.set(generation);
        let this = self.retain();
        let block = RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            if this.ivars().generation.get() != generation {
                return;
            }
            this.ivars().reparse_due.set(true);
            if let Some(refresh) = this.ivars().refresh.borrow().as_ref() {
                refresh();
            }
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(PAUSE, false, &block) };
    }

    /// Show every block the caret is not in as its widget. `look` names the
    /// width and colours: a new one draws the widgets again, the old ones
    /// shown (stretched) meanwhile; `interim` (a live resize) draws nothing
    /// new. Returns the widgets still to draw.
    pub fn update(&self, text: &NSTextView, source: &str, page: &crate::style::Page, look: &str, interim: bool) -> usize {
        let ivars = self.ivars();
        if !interim && *ivars.cache_key.borrow() != look {
            // `look` is "width:colours…": inline formulas do not depend on
            // the width, so a new width keeps them.
            let colours = |look: &str| look.split_once(':').map_or(String::new(), |(_, rest)| rest.to_owned());
            let width_only = colours(&ivars.cache_key.borrow()) == colours(look);
            let old = std::mem::take(&mut *ivars.cache.borrow_mut());
            let mut previous = ivars.previous.borrow_mut();
            if previous.len() > 6000 {
                previous.clear();
            }
            let mut kept = HashMap::new();
            for (markdown, drawn) in old {
                match drawn {
                    Some(drawn) if width_only && drawn.rise.is_some() => {
                        kept.insert(markdown, Some(drawn));
                    }
                    Some(drawn) if drawn.done => {
                        previous.insert(markdown, Some(drawn));
                    }
                    _ => {}
                }
            }
            *ivars.cache.borrow_mut() = kept;
            *ivars.cache_key.borrow_mut() = look.to_owned();
        }
        let source_changed = *ivars.parsed.borrow() != source;
        let (old, dropped) = self.follow(source);
        let selection = text.selectedRange();
        let (from, to) = (selection.location, selection.location + selection.length);
        // The caret's line shows its marks: the lines it left and entered
        // are laid out again when either has any.
        let line = text.string().lineRangeForRange(selection);
        let line = (line.location, line.location + line.length);
        let before = ivars.caret_line.replace(line);
        let mut lines = Vec::new();
        if before != line && !source_changed {
            let marks = ivars.marks.borrow();
            for (start, end) in [before, line] {
                if crate::live_plan::marks_in(&marks, &(start..end)) {
                    lines.push(start..end);
                }
            }
        }
        let blocks = ivars.blocks.borrow();
        // What the window shows, for drawing it first (no new layout).
        let length = text.string().length();
        let visible = visible_chars(text, 0.0, false).unwrap_or_else(|| {
            let at = text.enclosingScrollView().map_or(0.0, |scroll| {
                let height = scroll.documentView().map_or(0.0, |view| view.frame().size.height);
                if height <= 0.0 { 0.0 } else { scroll.contentView().bounds().origin.y / height }
            });
            let at = (length as f64 * at) as usize;
            at.saturating_sub(2000)..at + 4000
        });
        let landed = crate::render_cache::landed();
        let busy = crate::pictures::busy();
        let draw_span = crate::perf::span("widgets-draw");
        let started = Instant::now();
        let mut pending = 0;
        let (mut drew, mut failed, mut skipped, mut provisional) = (0, 0, 0, 0);
        let mut hidden = Vec::new();
        crate::pictures::begin();
        crate::pictures::deferring(true, || {
            let mut cache = ivars.cache.borrow_mut();
            if cache.len() > 6000 {
                cache.clear();
            }
            let previous = ivars.previous.borrow();
            for index in crate::live_plan::by_distance(&blocks, &visible) {
                let block = &blocks[index];
                // The caret on the block, at either end included, shows its text.
                if from <= block.end && to >= block.start {
                    continue;
                }
                let cached = cache.get(&block.markdown).cloned();
                let stale = match &cached {
                    None => true,
                    Some(Some(drawn)) => !drawn.done && drawn.landed != landed,
                    Some(None) => false,
                };
                // Inline formulas are lookups; blocks are drawn here, on budget.
                let afford = block.inline.is_some() || started.elapsed() < BUDGET;
                let drawn = if stale && afford && !interim {
                    let drawn = match &block.inline {
                        Some(tex) => inline_formula(tex, page, landed),
                        None => render(&block.markdown, page, landed),
                    };
                    cache.insert(block.markdown.clone(), drawn.clone());
                    drew += 1;
                    failed += usize::from(drawn.is_none());
                    drawn
                } else {
                    if stale {
                        pending += 1;
                        skipped += 1;
                    }
                    cached.flatten()
                };
                if drawn.as_ref().is_some_and(|drawn| !drawn.done) {
                    provisional += 1;
                    if busy {
                        pending += 1;
                    }
                }
                // Not drawn yet: the last look's drawing, else an inline
                // formula stays text until it is typeset (a block shows its
                // placeholders, sized).
                let shown = match drawn {
                    Some(drawn) if drawn.done || drawn.rise.is_none() => Some(drawn),
                    other => previous.get(&block.markdown).cloned().flatten().or(other.filter(|drawn| drawn.rise.is_none())),
                };
                let Some(drawn) = shown else { continue };
                hidden.push(Hidden { start: block.start, end: block.end, size: drawn.at(page.width), image: drawn.image.clone(), rise: drawn.rise });
            }
        });
        drop(blocks);
        drop(draw_span);
        let _ = crate::pictures::take_slots();
        let jobs = crate::pictures::take_jobs();
        if !jobs.is_empty() {
            crate::pictures::submit(jobs);
            pending = pending.max(1);
        }
        ivars.pending.set(pending);
        if std::env::var_os("REZE_WIDGET_LOG").is_some() {
            eprintln!(
                "widgets-update blocks={} hidden={} drew={drew} failed={failed} skipped={skipped} provisional={provisional} pending={pending} busy={busy} interim={interim} visible={visible:?} ms={:.1}",
                ivars.blocks.borrow().len(),
                hidden.len(),
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
        hidden.sort_by_key(|block| block.start);
        let mut ranges = crate::live_plan::changed(&old, &placed(&hidden));
        ranges.extend(dropped);
        ranges.extend(lines);
        let ranges = crate::live_plan::merge(ranges);
        if ranges.is_empty() {
            *ivars.hidden.borrow_mut() = hidden;
        } else {
            // A block opening or closing keeps the caret's line (or the top)
            // where it is; an edit has moved the text already.
            let keep = {
                let _span = crate::perf::span("widgets-anchor");
                if source_changed { None } else { anchor(text, from) }
            };
            *ivars.hidden.borrow_mut() = hidden;
            {
                let _span = crate::perf::span("widgets-invalidate");
                self.invalidate(text, &ranges);
            }
            if let Some(keep) = keep {
                let _span = crate::perf::span("widgets-restore");
                restore(text, keep);
            }
        }
        self.place(text, true);
        pending
    }

    /// Back to plain text (leaving Live).
    pub fn clear(&self, text: &NSTextView) {
        let old = std::mem::take(&mut *self.ivars().hidden.borrow_mut());
        let marks = std::mem::take(&mut *self.ivars().marks.borrow_mut());
        // Back in Live, the note is parsed (and its marks found) again.
        self.ivars().ever_parsed.set(false);
        self.ivars().pending.set(0);
        for view in self.ivars().views.borrow().iter() {
            view.setHidden(true);
        }
        if !old.is_empty() || !marks.is_empty() {
            let ranges = old.iter().map(|block| block.start..block.end).chain(marks.iter().map(|mark| mark.start..mark.end));
            self.invalidate(text, &crate::live_plan::merge(ranges.collect()));
        }
    }

    fn invalidate(&self, text: &NSTextView, ranges: &[Range<usize>]) {
        let Some(layout) = (unsafe { text.layoutManager() }) else { return };
        let length = text.string().length();
        for range in ranges {
            let start = range.start.min(length);
            let range = NSRange::new(start, range.end.min(length) - start);
            if range.length == 0 {
                continue;
            }
            unsafe {
                layout.invalidateGlyphsForCharacterRange_changeInLength_actualCharacterRange(range, 0, std::ptr::null_mut());
                layout.invalidateLayoutForCharacterRange_actualCharacterRange(range, std::ptr::null_mut());
            }
        }
    }

    /// Reposition once the current event is done.
    fn queue(&self) {
        if self.ivars().hidden.borrow().is_empty() || self.ivars().queued.replace(true) {
            return;
        }
        let this = self.retain();
        let block = RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            this.ivars().queued.set(false);
            if let Some(text) = this.ivars().text.borrow().clone() {
                this.place(&text, false);
            }
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.0, false, &block) };
    }

    /// Put a view over the space each widget near the screen keeps (views
    /// reused; the others hidden). `force` lays that stretch out first.
    fn place(&self, text: &NSTextView, force: bool) {
        let _span = crate::perf::span("widgets-place");
        let hidden = self.ivars().hidden.borrow();
        let mut views = self.ivars().views.borrow_mut();
        let near = if hidden.is_empty() { None } else { visible_chars(text, 1.0, force) };
        let (Some(near), Some(layout), Some(container)) = (near, unsafe { text.layoutManager() }, unsafe { text.textContainer() }) else {
            if hidden.is_empty() {
                for view in views.iter() {
                    view.setHidden(true);
                }
            }
            return;
        };
        let origin = text.textContainerOrigin();
        let length = text.string().length();
        let mtm = MainThreadMarker::from(self);
        let log = std::env::var_os("REZE_WIDGET_LOG").is_some();
        let first = hidden.partition_point(|block| block.end < near.start);
        let mut used = 0;
        for block in hidden[first..].iter().take_while(|block| block.start <= near.end) {
            if block.start >= length {
                break;
            }
            let glyph = layout.glyphIndexForCharacterAtIndex(block.start);
            // The top of the widget's line (grown to the widget's height).
            let rect = unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph, std::ptr::null_mut()) };
            let frame = frame(rect, origin, &container, block, &layout, glyph);
            if log {
                eprintln!("widget start={} end={} size={:?} line={:?} frame={:?}", block.start, block.end, (block.size.width, block.size.height), rect, frame);
            }
            match views.get(used) {
                Some(view) => {
                    view.show(&block.image);
                    if view.frame() != frame {
                        view.setFrame(frame);
                    }
                    if view.isHidden() {
                        view.setHidden(false);
                    }
                }
                None => {
                    let view = Widget::new(mtm, frame, &block.image);
                    text.addSubview(&view);
                    views.push(view);
                }
            }
            used += 1;
        }
        for view in views[used..].iter() {
            if !view.isHidden() {
                view.setHidden(true);
            }
        }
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
