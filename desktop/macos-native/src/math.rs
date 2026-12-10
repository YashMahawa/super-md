//! Formulas typeset by the shared engine, drawn as crisp inline pictures.

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::{NSAttributedStringAttachmentConveniences, NSImage, NSTextAttachment};
use objc2_foundation::{NSAttributedString, NSData, NSPoint, NSRect, NSSize};
use smd_document::{FormulaImage, MathSnippet};

/// GTK and Windows draw the engine's formulas 1.19× larger to match the text.
const FIT: f64 = 1.19;

/// Typeset every formula of a note, 128 at a time as the engine allows.
pub fn typeset(snippets: &[MathSnippet]) -> Vec<Option<FormulaImage>> {
    let mut out = Vec::with_capacity(snippets.len());
    for chunk in snippets.chunks(128) {
        match smd_core::reader_plan::formula_images_partial(chunk) {
            Ok(images) => out.extend(images),
            Err(_) => out.extend(chunk.iter().map(|_| None)),
        }
    }
    out
}

/// One formula as a text attachment for text at `size` points (the engine
/// sets for 18), rasterised at the screen's `scale` so it stays sharp on
/// Retina displays, in `ink` (RGB).
pub fn attachment(image: &FormulaImage, size: f64, scale: f64, ink: [u8; 3]) -> Option<Retained<NSAttributedString>> {
    let zoom = FIT * size / 18.0;
    let (width, height) = (image.width * zoom, image.height * zoom);
    let tree = resvg::usvg::Tree::from_str(&image.svg, &resvg::usvg::Options::default()).ok()?;
    let pixels = (width * scale).ceil().max(1.0) as u32;
    let rows = (height * scale).ceil().max(1.0) as u32;
    let mut bitmap = resvg::tiny_skia::Pixmap::new(pixels, rows)?;
    let fit = pixels as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(fit, fit), &mut bitmap.as_mut());
    for pixel in bitmap.pixels_mut() {
        let alpha = pixel.alpha();
        *pixel = resvg::tiny_skia::ColorU8::from_rgba(ink[0], ink[1], ink[2], alpha).premultiply();
    }
    let png = bitmap.encode_png().ok()?;
    let data = NSData::with_bytes(&png);
    let picture = NSImage::initWithData(NSImage::alloc(), &data)?;
    picture.setSize(NSSize::new(width, height));
    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(&picture));
    let descent = (image.height - image.baseline.unwrap_or(image.height)) * zoom - 0.75 * zoom;
    attachment.setBounds(NSRect::new(NSPoint::new(0.0, -descent.max(0.0)), NSSize::new(width, height)));
    Some(NSAttributedString::attributedStringWithAttachment(&attachment))
}
