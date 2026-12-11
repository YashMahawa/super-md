//! AppKit side of figures: SVGs drawn by resvg into pictures for text
//! attachments, and step-deck cards nested around their content.

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::{NSImage, NSMutableParagraphStyle, NSParagraphStyle, NSParagraphStyleAttributeName, NSTextBlock};
use objc2_foundation::{NSArray, NSData, NSMutableAttributedString, NSMutableCopying, NSRange};

/// An SVG drawn at the screen's `scale`, at `size` points (from the
/// natural size: `size(natural)`), now (`render_cache` draws Read's own
/// figures off the main thread).
pub fn svg_image(svg: &str, scale: f64, size: impl FnOnce((f64, f64)) -> (f64, f64)) -> Option<(Retained<NSImage>, (f64, f64))> {
    let natural = crate::render_cache::natural_size(svg)?;
    let (width, height) = size(natural);
    let png = crate::render_cache::svg_png(svg, (width, height), scale)?;
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png.png))?;
    Some((image, (width, height)))
}

/// Put every paragraph of `content` inside `outer` (a step card), keeping
/// the blocks it is already in (tables and code blocks) inside it.
pub fn nest(content: &NSMutableAttributedString, outer: &Retained<NSTextBlock>) {
    let length = content.length();
    let mut at = 0;
    while at < length {
        let mut range = NSRange::new(at, 0);
        let found = unsafe { content.attribute_atIndex_effectiveRange(NSParagraphStyleAttributeName, at, &mut range) };
        let style: Retained<NSMutableParagraphStyle> = match found.and_then(|object| object.downcast::<NSParagraphStyle>().ok()) {
            Some(style) => style.mutableCopy(),
            None => NSMutableParagraphStyle::new(),
        };
        let mut blocks = vec![outer.clone()];
        blocks.extend(style.textBlocks().to_vec());
        style.setTextBlocks(&NSArray::from_retained_slice(&blocks));
        let end = range.end().max(at + 1).min(length);
        unsafe {
            content.addAttribute_value_range(NSParagraphStyleAttributeName, &style, NSRange::new(at, end - at));
        }
        at = end;
    }
}
