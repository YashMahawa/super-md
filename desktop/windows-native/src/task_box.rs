//! A task list item's box: pure geometry shared by Read's layout and painter.

/// A task box, the same on every platform: a 0.92 em rounded square 0.5 em
/// before the item's text, centred on the middle of the first line's capitals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaskGeometry {
    pub left: f32,
    pub top: f32,
    pub size: f32,
    pub radius: f32,
    /// The hollow box's border (before the 1.5 px floor in device pixels).
    pub border: f32,
    pub check_stroke: f32,
    /// The check mark's three points, absolute.
    pub check: [(f32, f32); 3],
}

impl TaskGeometry {
    /// How far the box's middle sits above the baseline, in em: the middle of
    /// a capital (Manrope's cap height is 0.72 em). Centred on the x-height
    /// (0.26 em) a 0.92 em box hangs a fifth of an em below the baseline and
    /// reads low; here it overhangs the capitals evenly, as Android does.
    pub const CENTRE: f32 = 0.36;

    /// `em` is the body size, `text_left` where the item's text starts and
    /// `baseline` the first text line's baseline, all in the same units.
    pub fn new(em: f32, text_left: f32, baseline: f32) -> Self {
        let size = 0.92 * em;
        let left = text_left - 0.5 * em - size;
        let top = baseline - Self::CENTRE * em - size / 2.0;
        let at = |x: f32, y: f32| (left + x * size, top + y * size);
        Self {
            left,
            top,
            size,
            radius: 0.22 * size,
            border: 0.09 * size,
            check_stroke: 0.13 * size,
            check: [at(0.26, 0.53), at(0.43, 0.70), at(0.76, 0.33)],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TaskGeometry;

    #[test]
    fn task_box_hangs_before_the_text_on_the_capitals() {
        let em = 18.0;
        let box_ = TaskGeometry::new(em, 100.0, 40.0);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(near(box_.size, 16.56));
        assert!(near(box_.radius, 0.22 * 16.56));
        // 0.5 em between the box and the text.
        assert!(near(box_.left + box_.size, 100.0 - 9.0));
        // Its middle on the capitals' middle, overhanging the baseline by at most 0.1 em.
        assert!(near(box_.top + box_.size / 2.0, 40.0 - TaskGeometry::CENTRE * em));
        assert!(box_.top + box_.size - 40.0 <= 0.1 * em + 1e-3);
        assert!(near(box_.check_stroke, 0.13 * 16.56));
        for (x, y) in box_.check {
            assert!(x > box_.left && x < box_.left + box_.size);
            assert!(y > box_.top && y < box_.top + box_.size);
        }
        assert!(near(box_.check[1].0, box_.left + 0.43 * 16.56));
    }
}
