//! A task's checkbox, drawn instead of the `☐`/`☑` glyph the shared
//! document model keeps in the text (search, copy and screen readers still
//! see the glyph). Pure geometry, shared by the GTK and macOS apps, so a box
//! looks the same everywhere: every size follows the line's body font size.

// Each app uses its own part of it.
#![allow(dead_code)]

/// The box's side, in the line's em.
pub const SIZE: f64 = 0.92;
/// Corner radius, in box sides.
pub const RADIUS: f64 = 0.22;
/// Space between the box and the item's text, in em.
pub const GAP: f64 = 0.5;
/// The check mark's path, in box units from the top left corner (y down).
pub const CHECK: [(f64, f64); 3] = [(0.26, 0.53), (0.43, 0.70), (0.76, 0.33)];
/// The check mark's stroke, in box sides.
pub const CHECK_STROKE: f64 = 0.13;

/// The `☐ `/`☑ ` a task item's text starts with: `Some(checked)`.
pub fn marker(text: &str) -> Option<bool> {
    if text.starts_with("☐ ") {
        Some(false)
    } else if text.starts_with("☑ ") {
        Some(true)
    } else {
        None
    }
}

/// One box on a line, in the caller's units (pixels or points), y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaskBox {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub radius: f64,
    /// The unchecked outline's width (drawn inside the box).
    pub border: f64,
    pub check_stroke: f64,
}

impl TaskBox {
    /// A box whose left edge is at `x`, on a line whose text is `em` large
    /// with its baseline at `baseline` and an x-height of `x_height`.
    ///
    /// It is centred on the middle of the x-height but never drops below
    /// the baseline: a box taller than twice the x-height (the usual case)
    /// stands on the baseline like a capital letter.
    pub fn new(em: f64, x: f64, baseline: f64, x_height: f64) -> Self {
        let size = SIZE * em;
        let centred = baseline - x_height / 2.0 - size / 2.0;
        let y = centred.min(baseline - size);
        Self {
            x,
            y,
            size,
            radius: RADIUS * size,
            border: (0.09 * size).max(1.5),
            check_stroke: CHECK_STROKE * size,
        }
    }

    /// The check mark's three points.
    pub fn check(&self) -> [(f64, f64); 3] {
        CHECK.map(|(u, v)| (self.x + u * self.size, self.y + v * self.size))
    }

    /// Room the box and its gap take before the item's text.
    pub fn advance(em: f64) -> f64 {
        (SIZE + GAP) * em
    }
}

/// WCAG contrast ratio between two sRGB colours (0–1 channels).
pub fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let luminance = |rgb: [f64; 3]| {
        let channel = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
    };
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_the_document_models_glyphs() {
        assert_eq!(marker("☐ open"), Some(false));
        assert_eq!(marker("☑ done"), Some(true));
        assert_eq!(marker("• item"), None);
        assert_eq!(marker("☐"), None);
    }

    #[test]
    fn a_box_follows_the_font_size() {
        let small = TaskBox::new(18.0, 0.0, 30.0, 9.0);
        assert!((small.size - 16.56).abs() < 1e-9);
        assert!((small.radius - 0.22 * 16.56).abs() < 1e-9);
        // The outline never goes under 1.5 px; at large sizes it is 9 %.
        assert_eq!(small.border, 1.5);
        let large = TaskBox::new(40.0, 0.0, 60.0, 20.0);
        assert!((large.border - 0.09 * 36.8).abs() < 1e-9);
        assert!((large.check_stroke - 0.13 * 36.8).abs() < 1e-9);
        assert!((TaskBox::advance(18.0) - 1.42 * 18.0).abs() < 1e-9);
    }

    #[test]
    fn a_box_stands_on_the_baseline_or_centres_on_the_x_height() {
        // Manrope-like: x-height about half the em, so the box stands on
        // the baseline.
        let em = 20.0;
        let b = TaskBox::new(em, 5.0, 100.0, 10.0);
        assert!((b.y + b.size - 100.0).abs() < 1e-9, "{b:?}");
        // A tall x-height: centred on its middle, above the baseline.
        let tall = TaskBox::new(em, 5.0, 100.0, 19.0);
        assert!((tall.y + tall.size / 2.0 - 90.5).abs() < 1e-9, "{tall:?}");
        assert!(tall.y + tall.size < 100.0);
    }

    #[test]
    fn the_check_mark_stays_inside_the_box() {
        let b = TaskBox::new(18.0, 10.0, 40.0, 9.0);
        let points = b.check();
        assert_eq!(points[0], (10.0 + 0.26 * b.size, b.y + 0.53 * b.size));
        for (x, y) in points {
            let pad = b.check_stroke / 2.0;
            assert!(x - pad > b.x && x + pad < b.x + b.size, "{x}");
            assert!(y - pad > b.y && y + pad < b.y + b.size, "{y}");
        }
        // The short stroke goes down, the long one up to the right.
        assert!(points[1].1 > points[0].1 && points[2].1 < points[1].1);
    }

    #[test]
    fn contrast_is_wcag() {
        assert!((contrast([0.0; 3], [1.0; 3]) - 21.0).abs() < 1e-6);
        assert!((contrast([0.5; 3], [0.5; 3]) - 1.0).abs() < 1e-9);
    }
}
