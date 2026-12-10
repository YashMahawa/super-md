//! AppKit side of figures: SVGs drawn by resvg into pictures for text
//! attachments, and step-deck cards nested around their content.

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::{NSImage, NSMutableParagraphStyle, NSParagraphStyle, NSParagraphStyleAttributeName, NSTextBlock};
use objc2_foundation::{NSArray, NSData, NSMutableAttributedString, NSMutableCopying, NSRange};
use resvg::{tiny_skia, usvg};

thread_local! {
    /// System fonts, loaded once, so chart, tree and Mermaid labels draw.
    /// External references in an SVG are never fetched (as in GTK).
    static OPTIONS: usvg::Options<'static> = {
        let mut options = usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        options.font_family = "Helvetica Neue".to_owned();
        let fonts = options.fontdb_mut();
        fonts.load_system_fonts();
        fonts.set_sans_serif_family("Helvetica Neue");
        fonts.set_serif_family("Times New Roman");
        fonts.set_monospace_family("Menlo");
        options
    };
}

/// Hard cap on a drawn figure's pixels per side.
const MAX_PIXELS: f64 = 8192.0;

/// An SVG drawn at the screen's `scale`, at `size` points (from the
/// natural size: `size(natural)`).
pub fn svg_image(svg: &str, scale: f64, size: impl FnOnce((f64, f64)) -> (f64, f64)) -> Option<(Retained<NSImage>, (f64, f64))> {
    if svg.len() > 1_000_000 {
        return None;
    }
    let tree = OPTIONS.with(|options| usvg::Tree::from_str(svg, options)).ok()?;
    let natural = (f64::from(tree.size().width()), f64::from(tree.size().height()));
    let (width, height) = size(natural);
    if width < 1.0 || height < 1.0 {
        return None;
    }
    let pixels = (width * scale).ceil().clamp(1.0, MAX_PIXELS) as u32;
    let rows = (height * scale).ceil().clamp(1.0, MAX_PIXELS) as u32;
    let mut bitmap = tiny_skia::Pixmap::new(pixels, rows)?;
    let zoom_x = pixels as f32 / tree.size().width();
    let zoom_y = rows as f32 / tree.size().height();
    resvg::render(&tree, tiny_skia::Transform::from_scale(zoom_x, zoom_y), &mut bitmap.as_mut());
    let png = bitmap.encode_png().ok()?;
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png))?;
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
