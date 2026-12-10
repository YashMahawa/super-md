use resvg::tiny_skia::{self, Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use std::cell::{Cell, RefCell};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{StretchDIBits, BITMAPINFO, BI_RGB, DIB_RGB_COLORS, HDC, SRCCOPY},
};

#[derive(Default)]
pub struct Canvas {
    image: RefCell<Option<Pixmap>>,
    transfer: RefCell<Vec<u8>>,
    origin: Cell<(i32, i32)>,
}

impl Canvas {
    pub fn new() -> windows::core::Result<Self> {
        Ok(Self::default())
    }

    pub unsafe fn paint(
        &self,
        hdc: HDC,
        rect: RECT,
        background: u32,
        draw: impl FnOnce(&Self),
    ) -> windows::core::Result<()> {
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        {
            let mut image = self.image.borrow_mut();
            if image
                .as_ref()
                .is_none_or(|image| image.width() != width || image.height() != height)
            {
                *image = Pixmap::new(width, height);
            }
            let image = image
                .as_mut()
                .ok_or_else(windows::core::Error::from_thread)?;
            image.fill(color(background));
        }
        self.origin.set((rect.left, rect.top));
        draw(self);
        let image = self.image.borrow();
        let pixels = image.as_ref().unwrap().pixels();
        let mut transfer = self.transfer.borrow_mut();
        transfer.clear();
        transfer.reserve(pixels.len() * 4);
        for pixel in pixels {
            transfer.extend_from_slice(&[pixel.blue(), pixel.green(), pixel.red(), 255]);
        }

        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = width as i32;
        info.bmiHeader.biHeight = -(height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let rows = StretchDIBits(
            hdc,
            rect.left,
            rect.top,
            width as i32,
            height as i32,
            0,
            0,
            width as i32,
            height as i32,
            transfer.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if rows == 0 || rows == -1 {
            return Err(windows::core::Error::from_thread());
        }
        Ok(())
    }

    /// Draws an SVG document scaled to fill `rect`.
    pub unsafe fn svg(&self, rect: RECT, svg: &str) {
        let Ok(tree) = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()) else {
            return;
        };
        let mut storage = self.image.borrow_mut();
        let Some(image) = storage.as_mut() else {
            return;
        };
        let (x, y) = self.origin.get();
        let size = tree.size();
        let transform = Transform::from_translate((rect.left - x) as f32, (rect.top - y) as f32)
            .pre_scale(
                (rect.right - rect.left) as f32 / size.width(),
                (rect.bottom - rect.top) as f32 / size.height(),
            );
        resvg::render(&tree, transform, &mut image.as_mut());
    }

    pub unsafe fn pill(&self, rect: RECT, fill: u32, outline: Option<u32>) {
        let radius = (rect.bottom - rect.top).min(rect.right - rect.left).max(0) as f32 * 0.5;
        self.rounded(rect, radius, fill, outline);
    }

    /// Fill a shape with per-corner radii (top left, top right, bottom
    /// right, bottom left), as GTK's grouped rows and segments.
    pub unsafe fn corners(&self, rect: RECT, radii: [f32; 4], fill: u32) {
        let mut storage = self.image.borrow_mut();
        let Some(image) = storage.as_mut() else {
            return;
        };
        let (x, y) = self.origin.get();
        let Some(path) = corner_path(
            (rect.left - x) as f32,
            (rect.top - y) as f32,
            (rect.right - x) as f32,
            (rect.bottom - y) as f32,
            radii,
        ) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color(fill));
        image.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }

    pub unsafe fn rounded(&self, rect: RECT, radius: f32, fill: u32, outline: Option<u32>) {
        let mut storage = self.image.borrow_mut();
        let Some(image) = storage.as_mut() else {
            return;
        };
        let (x, y) = self.origin.get();
        let strong = STRONG_FOCUS.load(std::sync::atomic::Ordering::Relaxed);
        let width = if strong { 3.0 } else { 1.0 };
        let inset = if outline.is_some() { width * 0.5 } else { 0.0 };
        let left = (rect.left - x) as f32 + inset;
        let top = (rect.top - y) as f32 + inset;
        let right = (rect.right - x) as f32 - inset;
        let bottom = (rect.bottom - y) as f32 - inset;
        let max_radius = (right - left).min(bottom - top) * 0.5;
        if max_radius <= 0.0 {
            return;
        }
        let radius = radius.min(max_radius);
        let Some(path) = rounded_path(left, top, right, bottom, radius) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color(fill));
        image.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        if let Some(ink) = outline {
            paint.set_color(color(ink));
            image.stroke_path(
                &path,
                &paint,
                &Stroke { width, ..Stroke::default() },
                Transform::identity(),
                None,
            );
        }
    }
}

/// Settings › Accessibility › Strong focus rings: 3 px outlines, as GTK.
pub static STRONG_FOCUS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn rounded_path(left: f32, top: f32, right: f32, bottom: f32, radius: f32) -> Option<tiny_skia::Path> {
    corner_path(left, top, right, bottom, [radius; 4])
}

/// A rectangle with its own radius at each corner: top left, top right,
/// bottom right, bottom left.
fn corner_path(left: f32, top: f32, right: f32, bottom: f32, radii: [f32; 4]) -> Option<tiny_skia::Path> {
    const K: f32 = 0.552_284_8;
    let most = (right - left).min(bottom - top) * 0.5;
    let [a, b, c, d] = radii.map(|r| r.clamp(0.0, most.max(0.0)));
    let mut path = PathBuilder::new();
    path.move_to(left + a, top);
    path.line_to(right - b, top);
    path.cubic_to(right - b + b * K, top, right, top + b - b * K, right, top + b);
    path.line_to(right, bottom - c);
    path.cubic_to(right, bottom - c + c * K, right - c + c * K, bottom, right - c, bottom);
    path.line_to(left + d, bottom);
    path.cubic_to(left + d - d * K, bottom, left, bottom - d + d * K, left, bottom - d);
    path.line_to(left, top + a);
    path.cubic_to(left, top + a - a * K, left + a - a * K, top, left + a, top);
    path.close();
    path.finish()
}

fn color(rgb: u32) -> Color {
    Color::from_rgba8(rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255)
}
