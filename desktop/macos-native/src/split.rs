//! Split mode, as GTK's: the source on the left, the reader on the right,
//! the reader following the source as it scrolls (and the source the
//! reader while the pointer is over it). Positions map through the rendered
//! blocks' anchors: each block's start in the reader and in the source,
//! linear between the two around the top of the leading pane.

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAutoresizingMaskOptions, NSScrollView, NSTextView};
use objc2_foundation::{NSAttributedString, NSNumber, NSPoint, NSRange, NSRect, NSSize, NSString};

/// The attribute that marks a block's start in Read with its source offset
/// (UTF-16, as AppKit counts).
pub const SOURCE: &str = "RezeSource";

/// GTK offers Split from this window width.
pub const MIN_WIDTH: f64 = 1000.0;

pub struct Pane {
    pub scroll: Retained<NSScrollView>,
    pub text: Retained<NSTextView>,
}

impl Pane {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Self {
        let scroll: Retained<NSScrollView> = NSTextView::scrollableTextView(mtm);
        scroll.setFrame(frame);
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        scroll.setHidden(true);
        let text: Retained<NSTextView> = scroll.documentView().expect("document view").downcast::<NSTextView>().expect("text view");
        text.setEditable(false);
        text.setSelectable(true);
        text.setRichText(true);
        text.setTextContainerInset(NSSize::new(24.0, 28.0));
        // TextKit 1, for tables and code blocks.
        // Scroll sync asks where a character sits: only its stretch of a
        // long note is laid out (AppKit falls back where it must).
        if let Some(layout) = unsafe { text.layoutManager() } {
            layout.setAllowsNonContiguousLayout(true);
        }
        plain_links(&text);
        scroll.contentView().setPostsBoundsChangedNotifications(true);
        Self { scroll, text }
    }

    /// Show `content`, keeping the scroll position.
    pub fn fill(&self, content: &NSAttributedString) {
        let clip = self.scroll.contentView();
        let origin = clip.bounds().origin;
        if let Some(storage) = unsafe { self.text.textStorage() } {
            storage.setAttributedString(content);
        }
        clip.scrollToPoint(origin);
        self.scroll.reflectScrolledClipView(&clip);
    }
}

/// The reader's anchors: (reader character, source character).
/// Links drawn in the colours Read wrote them in (the accent, or a
/// callout's own colour on its fold title), with the pointing hand.
pub fn plain_links(text: &NSTextView) {
    let cursor = objc2_app_kit::NSCursor::pointingHandCursor();
    // Set once: setting them again lays the whole text out anew (0.8 s on
    // a long note), though nothing changed.
    let set = text.linkTextAttributes().is_some_and(|now| {
        now.count() == 1 && unsafe { now.objectForKey(objc2_app_kit::NSCursorAttributeName) }.is_some_and(|value| std::ptr::eq(&*value as *const _ as *const u8, &*cursor as *const _ as *const u8))
    });
    if set {
        return;
    }
    let keys: [&objc2_foundation::NSString; 1] = unsafe { [objc2_app_kit::NSCursorAttributeName] };
    let values: [&objc2::runtime::AnyObject; 1] = [&cursor];
    unsafe { text.setLinkTextAttributes(Some(&objc2_foundation::NSDictionary::from_slices(&keys, &values))) };
}

pub fn anchors(reader: &NSTextView) -> Vec<(usize, usize)> {
    let Some(storage) = (unsafe { reader.textStorage() }) else { return Vec::new() };
    let key = NSString::from_str(SOURCE);
    let length = storage.length();
    let mut out = Vec::new();
    let mut at = 0;
    while at < length {
        let mut span = NSRange::new(0, 0);
        let value = unsafe { storage.attribute_atIndex_effectiveRange(&key, at, &mut span) };
        if let Some(number) = value.and_then(|value| value.downcast::<NSNumber>().ok()) {
            out.push((span.location, number.as_usize()));
        }
        at = (span.location + span.length).max(at + 1);
    }
    out.sort_unstable();
    out
}

/// The character at the top of `view`'s visible part.
pub fn top_character(view: &NSTextView, top: f64) -> Option<usize> {
    let (layout, container) = (unsafe { view.layoutManager() }?, unsafe { view.textContainer() }?);
    let inset = view.textContainerInset();
    let point = NSPoint::new(inset.width + 4.0, (top - inset.height).max(0.0) + 1.0);
    let glyph = layout.glyphIndexForPoint_inTextContainer(point, &container);
    Some(layout.characterIndexForGlyphAtIndex(glyph))
}

/// Where `character` sits down `view`, in its own coordinates.
pub fn y_of(view: &NSTextView, character: usize) -> Option<f64> {
    let (layout, container) = (unsafe { view.layoutManager() }?, unsafe { view.textContainer() }?);
    let length = unsafe { view.textStorage() }?.length();
    if length == 0 {
        return Some(0.0);
    }
    let range = NSRange::new(character.min(length - 1), 1);
    let glyphs = unsafe { layout.glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut()) };
    let rect = layout.boundingRectForGlyphRange_inTextContainer(glyphs, &container);
    Some(rect.origin.y + view.textContainerInset().height)
}

fn bottom(scroll: &NSScrollView) -> f64 {
    let document = scroll.documentView().map_or(0.0, |view| view.frame().size.height);
    (document - scroll.contentView().bounds().size.height).max(0.0)
}

/// Scroll `other` to match `lead` (`from_reader` when the reader leads).
pub fn follow(lead: (&NSScrollView, &NSTextView), other: (&NSScrollView, &NSTextView), anchors: &[(usize, usize)], from_reader: bool) {
    if anchors.is_empty() {
        return;
    }
    let top = lead.0.contentView().bounds().origin.y;
    let target = if top <= 0.5 {
        0.0
    } else if top >= bottom(lead.0) - 0.5 {
        bottom(other.0)
    } else {
        let Some(offset) = top_character(lead.1, top) else { return };
        let key = |anchor: &(usize, usize)| if from_reader { anchor.0 } else { anchor.1 };
        let mut sorted: Vec<(usize, usize)> = anchors.to_vec();
        sorted.sort_by_key(key);
        let after = sorted.partition_point(|anchor| key(anchor) <= offset);
        let point = |anchor: &(usize, usize)| -> Option<(f64, f64)> {
            let (lead_at, other_at) = if from_reader { (anchor.0, anchor.1) } else { (anchor.1, anchor.0) };
            Some((y_of(lead.1, lead_at)?, y_of(other.1, other_at)?))
        };
        let mut points = Vec::with_capacity(2);
        if after > 0 {
            points.extend(point(&sorted[after - 1]));
        }
        if let Some(next) = sorted.get(after) {
            points.extend(point(next));
        }
        if points.is_empty() {
            return;
        }
        smd_document::editing::interpolate(&points, top)
    };
    let clip = other.0.contentView();
    let x = clip.bounds().origin.x;
    clip.scrollToPoint(NSPoint::new(x, target.clamp(0.0, bottom(other.0))));
    other.0.reflectScrolledClipView(&clip);
}
