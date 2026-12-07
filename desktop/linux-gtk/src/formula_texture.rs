use resvg::{tiny_skia, usvg};
use gtk::{gdk, glib, prelude::*};

mod imp {
    use gtk::{gdk, glib, prelude::*, subclass::prelude::*};
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct FormulaTexture {
        pub(super) image: RefCell<Option<gdk::Texture>>,
        pub(super) size: Cell<(i32, i32)>,
        pub(super) adaptive: Cell<bool>,
        /// Vector content drawn instead of `image`, sharp at any zoom.
        pub(super) vector: RefCell<Option<super::VectorTexture>>,
        /// Bitmap pixels per logical pixel of a picture.
        pub(super) density: Cell<f64>,
        /// A note picture: rounded 12 px with a 1 px outline, as the Qt
        /// reader's `.markdown-body img`.
        pub(super) framed: Cell<bool>,
        /// The current Find match is inside this picture (its text).
        pub(super) found: Cell<bool>,
        /// Pixels an inline formula may overhang above and below its line
        /// box without making the line taller (a browser's leading does the
        /// same for KaTeX): the reported height excludes them.
        pub(super) bleed: Cell<(f64, f64)>,
        /// Ink of the text around an inline formula (a coloured heading,
        /// callout title or span), painted over its single-colour glyphs.
        pub(super) tint: Cell<Option<gdk::RGBA>>,
        /// The formula draws in one colour only, so it may take a tint.
        pub(super) monochrome: Cell<bool>,
        /// An animated GIF's frames, drawn over `image` once decoded.
        pub(super) gif: RefCell<Option<std::rc::Rc<crate::animation::Gif>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FormulaTexture {
        const NAME: &'static str = "SuperMdFormulaTexture";
        type Type = super::FormulaTexture;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for FormulaTexture {}

    impl PaintableImpl for FormulaTexture {
        fn flags(&self) -> gdk::PaintableFlags {
            if self.adaptive.get() || self.vector.borrow().is_some() {
                gdk::PaintableFlags::empty()
            } else {
                gdk::PaintableFlags::STATIC_SIZE | gdk::PaintableFlags::STATIC_CONTENTS
            }
        }

        fn intrinsic_width(&self) -> i32 {
            self.size.get().0
        }

        fn intrinsic_height(&self) -> i32 {
            let (top, bottom) = self.bleed.get();
            (f64::from(self.size.get().1) - top - bottom).round().max(1.0) as i32
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let (top, bottom) = self.bleed.get();
            if top > 0.0 || bottom > 0.0 {
                let reported = f64::from(self.intrinsic_height().max(1));
                let ratio = height / reported;
                let snap = snapshot.downcast_ref::<gtk::Snapshot>().unwrap();
                snap.save();
                snap.translate(&gtk::graphene::Point::new(0.0, (-top * ratio) as f32));
                self.draw(snapshot, width, height + (top + bottom) * ratio);
                snap.restore();
                return;
            }
            self.draw(snapshot, width, height);
        }
    }

    impl FormulaTexture {
        fn draw(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let framed = self.framed.get() && width > 24.0 && height > 24.0;
            let snap = snapshot.downcast_ref::<gtk::Snapshot>().unwrap();
            let shape = gtk::gsk::RoundedRect::from_rect(
                gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
                12.0,
            );
            if framed {
                snap.push_rounded_clip(&shape);
            }
            if let Some(vector) = self.vector.borrow().as_ref() {
                let tint = self.tint.get();
                if let Some(tint) = tint {
                    // Keep coverage (alpha), replace the colour.
                    let mut keep = [0.0f32; 16];
                    keep[15] = 1.0;
                    snap.push_color_matrix(
                        &gtk::graphene::Matrix::from_float(keep),
                        &gtk::graphene::Vec4::new(tint.red(), tint.green(), tint.blue(), 0.0),
                    );
                }
                vector.snapshot(snapshot, width, height);
                if tint.is_some() {
                    snap.pop();
                }
            } else if let Some(frame) = self.gif.borrow().as_ref().and_then(|gif| gif.frame()) {
                super::draw_texture(snap, &frame, width, height);
            } else if let Some(texture) = self.image.borrow().as_ref() {
                super::draw_texture(snap, texture, width, height);
            }
            if framed {
                snap.pop();
                let edge = crate::appearance::Skin::role("outline");
                snap.append_border(&shape, &[1.0; 4], &[edge; 4]);
            }
            if self.found.get() {
                let accent = crate::appearance::Skin::role("primary");
                snap.append_border(&shape, &[3.0; 4], &[accent; 4]);
            }
        }
    }
}

glib::wrapper! {
    pub struct FormulaTexture(ObjectSubclass<imp::FormulaTexture>) @implements gdk::Paintable;
}

impl FormulaTexture {
    pub(super) fn new(texture: gdk::Texture, scale: f64) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let paintable: Self = glib::Object::new();
        let width = (f64::from(texture.width()) / scale).ceil() as i32;
        let height = (f64::from(texture.height()) / scale).ceil() as i32;
        paintable.imp().size.set((width, height));
        paintable.imp().image.replace(Some(texture));
        paintable
    }

    /// Wrap vector content; it reports no bitmap, since the shared vector
    /// cache owns and bounds its rasters.
    pub(super) fn vector(vector: VectorTexture) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let paintable: Self = glib::Object::new();
        paintable
            .imp()
            .size
            .set((vector.intrinsic_width(), vector.intrinsic_height()));
        let weak = paintable.downgrade();
        vector.connect_invalidate_contents(move |_| {
            if let Some(outer) = weak.upgrade() {
                outer.invalidate_contents();
            }
        });
        paintable.imp().vector.replace(Some(vector));
        paintable
    }

    pub(super) fn picture(texture: gdk::Texture) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let picture = Self::new(texture, 1.0);
        picture.imp().adaptive.set(true);
        picture
    }

    /// Animate a GIF picture while it is on screen.
    pub(super) fn animate(&self, source: crate::assets::Image) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().gif.replace(Some(crate::animation::Gif::new(source, self)));
    }

    /// The same formula drawn in the ink of its surrounding text, sharing
    /// the vector and its rasters. `None` when it already matches or uses
    /// colours of its own (`\color`), which a tint would flatten.
    pub(super) fn tinted(&self, ink: &gdk::RGBA, base: &gdk::RGBA) -> Option<Self> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        let same = |a: &gdk::RGBA, b: &gdk::RGBA| {
            [a.red() - b.red(), a.green() - b.green(), a.blue() - b.blue()].iter().all(|d| d.abs() < 0.01)
        };
        if !imp.monochrome.get() || same(ink, base) {
            return None;
        }
        let vector = imp.vector.borrow().clone()?;
        let copy = Self::vector(vector);
        copy.imp().bleed.set(imp.bleed.get());
        copy.imp().monochrome.set(true);
        copy.imp().tint.set(Some(*ink));
        Some(copy)
    }

    pub(super) fn set_monochrome(&self, monochrome: bool) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().monochrome.set(monochrome);
    }

    /// Let an inline formula overhang its line by `top`/`bottom` pixels.
    pub(super) fn set_bleed(&self, top: f64, bottom: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().bleed.set((top.max(0.0), bottom.max(0.0)));
    }

    /// Draw as a note picture (rounded, outlined).
    pub(super) fn set_framed(&self, framed: bool) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().framed.set(framed);
    }

    /// Outline the picture as the active Find match.
    pub(super) fn set_found(&self, found: bool) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self.imp().found.replace(found) != found {
            self.invalidate_contents();
        }
    }

    pub(super) fn is_vector(&self) -> bool {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().vector.borrow().is_some()
    }

    pub(super) fn bitmap(&self) -> Option<gdk::Texture> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().image.borrow().clone()
    }

    pub(super) fn discard_bitmap(&self) -> u32 {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let texture = self.imp().image.take();
        if let Some(texture) = texture {
            self.invalidate_contents();
            return texture.width() as u32 * texture.height() as u32 * 4;
        }
        0
    }

    pub(super) fn set_bitmap(&self, texture: gdk::Texture) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let width = f64::from(self.imp().size.get().0.max(1));
        self.imp().density.set(f64::from(texture.width()) / width);
        self.imp().image.replace(Some(texture));
        self.invalidate_contents();
    }

    /// Bitmap pixels per logical pixel; pictures are re-rendered when the
    /// reader needs more than this.
    pub(super) fn density(&self) -> f64 {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().density.get()
    }

    pub(super) fn resize_picture(&self, width: i32, height: i32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self.imp().size.replace((width, height)) != (width, height) {
            if let Some(texture) = self.imp().image.borrow().as_ref() {
                self.imp().density.set(f64::from(texture.width()) / f64::from(width.max(1)));
            }
            self.invalidate_size();
        }
    }
}

/// The colour text has at `iter`: the highest-priority tag that sets one
/// (Find's highlight and Live's maths-source colours aside), else `base`.
pub(super) fn ink_at(iter: &gtk::TextIter, base: gdk::RGBA) -> gdk::RGBA {
    iter.tags()
        .iter()
        .rev()
        .filter(|tag| !tag.name().is_some_and(|name| name.starts_with("find-") || name.starts_with("live-math")))
        .find(|tag| tag.is_foreground_set())
        .and_then(|tag| tag.foreground_rgba())
        .unwrap_or(base)
}

// Device pixels per logical pixel for vector graphics: the screen scale
// times the document zoom. Set by `zoom_surface` whenever it lays out.
thread_local! {
    static DEVICE_SCALE: std::cell::Cell<f64> = const { std::cell::Cell::new(1.0) };
    static DENSITY_LISTENERS: std::cell::RefCell<Vec<Box<dyn Fn() -> bool>>> = std::cell::RefCell::new(Vec::new());
    static CACHE: std::cell::RefCell<VectorCache> = std::cell::RefCell::new(VectorCache::default());
}

/// Cap on rasterised vector bitmaps; least recently drawn ones go first and
/// are rasterised again the next time they are drawn.
const VECTOR_CACHE_BYTES: usize = 160 * 1024 * 1024;

#[derive(Default)]
struct VectorCache {
    bytes: usize,
    clock: u64,
    entries: Vec<(glib::WeakRef<VectorTexture>, u64, usize)>,
}

/// Snap raster density to half-octave steps (rounded up) so zoom glides
/// reuse a bitmap until it is visibly too coarse.
fn snapped(scale: f64) -> f64 {
    let step = (scale.max(0.25).log2() * 2.0).ceil() / 2.0;
    2f64.powf(step).min(8.0)
}

/// Draw a raster of a `width` x `height` logical box. A bitmap that matches
/// the device size (a vector rasterised at the settled scale) is drawn in
/// device space: the zoom transform is undone first, because GSK renders a
/// scaled-texture node into an offscreen at the node's own size and then
/// stretches that by the transform, which at 300% showed a 1x bitmap blown
/// up 3x and at 101% resampled every edge. Nearest at 1:1 then snaps each
/// bitmap pixel to one screen pixel, as browsers do. While a zoom moves, or
/// for a downscaled photo, it filters (trilinear only when shrunk well).
pub(super) fn draw_texture(snapshot: &gtk::Snapshot, texture: &gdk::Texture, width: f64, height: f64) {
    let scale = DEVICE_SCALE.with(std::cell::Cell::get);
    let (device_w, device_h) = (width * scale, height * scale);
    let (pixels_w, pixels_h) = (f64::from(texture.width()), f64::from(texture.height()));
    let (filter, w, h) = if (pixels_w - device_w).abs() <= 1.0 && (pixels_h - device_h).abs() <= 1.0 {
        (gtk::gsk::ScalingFilter::Nearest, pixels_w, pixels_h)
    } else if pixels_w > device_w * 1.6 {
        (gtk::gsk::ScalingFilter::Trilinear, device_w, device_h)
    } else {
        (gtk::gsk::ScalingFilter::Linear, device_w, device_h)
    };
    let rect = gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
    if (scale - 1.0).abs() <= 1e-4 {
        snapshot.append_scaled_texture(texture, filter, &rect);
    } else {
        snapshot.save();
        snapshot.scale((1.0 / scale) as f32, (1.0 / scale) as f32);
        snapshot.append_scaled_texture(texture, filter, &rect);
        snapshot.restore();
    }
}

/// Device pixels a vector may cover and still be rasterised while drawing;
/// larger ones (diagrams) render on a worker thread.
const SYNC_PIXELS: f64 = 2_500_000.0;

/// How long the zoom must rest before vectors are redrawn at the new scale.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(140);

thread_local! {
    /// The scale vectors are rasterised at: the device scale once a zoom
    /// glide has come to rest (bitmaps are scaled while it moves).
    static SETTLED_SCALE: std::cell::Cell<f64> = const { std::cell::Cell::new(1.0) };
    static SETTLE_TIMER: std::cell::RefCell<Option<glib::SourceId>> = const { std::cell::RefCell::new(None) };
}

/// Vectors are drawn as a browser draws SVG: rasterised at exactly the
/// device scale, so each bitmap pixel lands on one screen pixel (the same
/// result as drawing the paths), then reused while scrolling. No rounding:
/// a density even 0.5% off makes a wide diagram a few pixels too big or
/// small, and resampling it softens every edge.
fn exact(scale: f64) -> f64 {
    scale.clamp(0.25, 8.0)
}

/// Densities this close are the same (float noise from the zoom maths).
fn same_density(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-4 * a.max(b)
}

/// The raster density pictures should have now (snapped, see `snapped`).
pub(super) fn device_density() -> f64 {
    snapped(DEVICE_SCALE.with(std::cell::Cell::get))
}

/// Call `listener` whenever `device_density` changes; it returns `false`
/// once its owner is gone.
pub(super) fn on_density_change(listener: impl Fn() -> bool + 'static) {
    DENSITY_LISTENERS.with(|listeners| listeners.borrow_mut().push(Box::new(listener)));
}

pub(super) fn set_device_scale(scale: f64) {
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let previous = DEVICE_SCALE.with(|cell| cell.replace(scale));
    if !same_density(exact(scale), SETTLED_SCALE.with(std::cell::Cell::get)) {
        let empty = CACHE.with(|cache| cache.borrow().entries.is_empty());
        SETTLE_TIMER.with(|timer| {
            if let Some(source) = timer.borrow_mut().take() {
                source.remove();
            }
        });
        if empty {
            settle();
        } else {
            let source = glib::timeout_add_local_once(SETTLE, || {
                SETTLE_TIMER.with(|timer| timer.borrow_mut().take());
                settle();
            });
            SETTLE_TIMER.with(|timer| timer.replace(Some(source)));
        }
    }
    if snapped(previous) != snapped(scale) {
        let listeners = DENSITY_LISTENERS.with(|listeners| std::mem::take(&mut *listeners.borrow_mut()));
        let kept: Vec<_> = listeners.into_iter().filter(|listener| listener()).collect();
        DENSITY_LISTENERS.with(|listeners| {
            let mut listeners = listeners.borrow_mut();
            let added = std::mem::take(&mut *listeners);
            *listeners = kept;
            listeners.extend(added);
        });
    }
}

/// The zoom has come to rest: redraw the vectors on screen at its scale.
fn settle() {
    let scale = exact(DEVICE_SCALE.with(std::cell::Cell::get));
    if same_density(SETTLED_SCALE.with(|cell| cell.replace(scale)), scale) {
        return;
    }
    // Only drawn paintables re-rasterise; the rest stay cheap.
    let live: Vec<_> = CACHE.with(|cache| {
        cache.borrow().entries.iter().filter_map(|(weak, _, _)| weak.upgrade()).collect()
    });
    for texture in live {
        texture.invalidate_contents();
    }
}

mod vector_imp {
    use gtk::{gdk, glib, prelude::*, subclass::prelude::*};
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct VectorTexture {
        pub(super) tree: RefCell<Option<std::sync::Arc<resvg::usvg::Tree>>>,
        pub(super) size: Cell<(f64, f64)>,
        pub(super) image: RefCell<Option<(gdk::Texture, f64)>>,
        /// Density a worker is rasterising at; 0 when idle.
        pub(super) pending: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for VectorTexture {
        const NAME: &'static str = "SuperMdVectorTexture";
        type Type = super::VectorTexture;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for VectorTexture {
        fn dispose(&self) {
            if let Some((texture, _)) = self.image.take() {
                super::release(texture_bytes(&texture));
            }
        }
    }

    fn texture_bytes(texture: &gdk::Texture) -> usize {
        texture.width() as usize * texture.height() as usize * 4
    }

    impl PaintableImpl for VectorTexture {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE
        }

        fn intrinsic_width(&self) -> i32 {
            self.size.get().0.ceil() as i32
        }

        fn intrinsic_height(&self) -> i32 {
            self.size.get().1.ceil() as i32
        }

        fn intrinsic_aspect_ratio(&self) -> f64 {
            let (width, height) = self.size.get();
            if height > 0.0 { width / height } else { 0.0 }
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            // A cached bitmap at the current density. Drawing the SVG as GSK
            // paths every frame made scrolling past diagrams stutter and
            // left hairline seams in formulas at some zoom levels.
            if let Some(texture) = self.obj().texture_for(width, height) {
                let snapshot = snapshot.downcast_ref::<gtk::Snapshot>().unwrap();
                super::draw_texture(snapshot, &texture, width, height);
            }
        }
    }
}

glib::wrapper! {
    /// An SVG kept as vectors and rasterised on demand at the current
    /// zoom and screen scale, so formulas and diagrams stay sharp.
    pub struct VectorTexture(ObjectSubclass<vector_imp::VectorTexture>) @implements gdk::Paintable;
}

fn release(bytes: usize) {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.bytes = cache.bytes.saturating_sub(bytes);
    });
}

impl VectorTexture {
    /// `width`/`height` are the logical size the SVG is laid out at.
    pub(super) fn new(tree: std::rc::Rc<usvg::Tree>, width: f64, height: f64) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let paintable: Self = glib::Object::new();
        let tree = std::rc::Rc::try_unwrap(tree).unwrap_or_else(|shared| (*shared).clone());
        paintable.imp().tree.replace(Some(std::sync::Arc::new(tree)));
        paintable.imp().size.set((width.max(1.0), height.max(1.0)));
        paintable
    }

    fn store(&self, texture: gdk::Texture, density: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let bytes = texture.width() as usize * texture.height() as usize * 4;
        if let Some((old, _)) = self.imp().image.replace(Some((texture, density))) {
            release(old.width() as usize * old.height() as usize * 4);
        }
        CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.bytes += bytes;
            cache.entries.retain(|(weak, _, _)| weak.upgrade().is_some());
        });
    }

    fn texture_for(&self, width: f64, height: f64) -> Option<gdk::Texture> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        let density = SETTLED_SCALE.with(std::cell::Cell::get);
        let small = width * height * density * density <= SYNC_PIXELS;
        let current = imp.image.borrow().clone();
        if let Some((texture, at)) = &current {
            if (*at - density).abs() < 1e-6 {
                self.touch();
                return Some(texture.clone());
            }
        }
        let tree = imp.tree.borrow().clone()?;
        if small {
            let texture = to_texture(rasterize(&tree, width * density, height * density)?);
            self.store(texture.clone(), density);
            self.touch();
            return Some(texture);
        }
        // Large: keep showing the old bitmap (or a quick low-density one)
        // while a worker renders the sharp one.
        let shown = match current {
            Some((texture, _)) => texture,
            None => {
                let preview = (density * 0.5).max(0.25);
                let texture = to_texture(rasterize(&tree, width * preview, height * preview)?);
                self.store(texture.clone(), preview);
                texture
            }
        };
        if (imp.pending.get() - density).abs() > 1e-6 {
            imp.pending.set(density);
            let weak = self.downgrade();
            let (w, h) = (width * density, height * density);
            glib::MainContext::default().spawn_local(async move {
                let pixels = gtk::gio::spawn_blocking(move || rasterize(&tree, w, h)).await;
                let Some(texture) = weak.upgrade() else { return };
                if (texture.imp().pending.get() - density).abs() > 1e-6 {
                    return;
                }
                texture.imp().pending.set(0.0);
                if let Ok(Some(pixels)) = pixels {
                    texture.store(to_texture(pixels), density);
                    texture.touch();
                    texture.invalidate_contents();
                }
            });
        }
        self.touch();
        Some(shown)
    }

    fn touch(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let bytes = self
            .imp()
            .image
            .borrow()
            .as_ref()
            .map_or(0, |(texture, _)| texture.width() as usize * texture.height() as usize * 4);
        let evict: Vec<VectorTexture> = CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.clock += 1;
            let now = cache.clock;
            if let Some(entry) = cache
                .entries
                .iter_mut()
                .find(|(weak, _, _)| weak.upgrade().as_ref() == Some(self))
            {
                entry.1 = now;
                entry.2 = bytes;
            } else {
                cache.entries.push((self.downgrade(), now, bytes));
            }
            if cache.bytes <= VECTOR_CACHE_BYTES {
                return Vec::new();
            }
            let mut order: Vec<_> = cache
                .entries
                .iter()
                .filter(|(_, used, size)| *used != now && *size > 0)
                .map(|(weak, used, size)| (*used, *size, weak.clone()))
                .collect();
            order.sort_by_key(|(used, _, _)| *used);
            let mut excess = cache.bytes - VECTOR_CACHE_BYTES;
            let mut victims = Vec::new();
            for (_, size, weak) in order {
                if excess == 0 {
                    break;
                }
                if let Some(texture) = weak.upgrade() {
                    excess = excess.saturating_sub(size);
                    victims.push(texture);
                }
            }
            victims
        });
        for victim in evict {
            if let Some((texture, _)) = victim.imp().image.take() {
                release(texture.width() as usize * texture.height() as usize * 4);
            }
            CACHE.with(|cache| {
                if let Some(entry) = cache
                    .borrow_mut()
                    .entries
                    .iter_mut()
                    .find(|(weak, _, _)| weak.upgrade().as_ref() == Some(&victim))
                {
                    entry.2 = 0;
                }
            });
        }
    }
}

/// Premultiplied RGBA pixels of `tree` at `width`×`height` device pixels.
fn rasterize(tree: &usvg::Tree, width: f64, height: f64) -> Option<(u32, u32, Vec<u8>)> {
    let size = tree.size();
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    // Bound a single bitmap to 64 MB; huge zoomed diagrams fall back to the
    // largest bitmap that fits and are scaled up by GTK.
    let limit = (64.0 * 1024.0 * 1024.0 / 4.0 / (width * height)).sqrt().min(1.0);
    let width = (width * limit).ceil().max(1.0) as u32;
    let height = (height * limit).ceil().max(1.0) as u32;
    let mut pixels = tiny_skia::Pixmap::new(width, height)?;
    let transform = tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(tree, transform, &mut pixels.as_mut());
    Some((width, height, pixels.take()))
}

fn to_texture((width, height, pixels): (u32, u32, Vec<u8>)) -> gdk::Texture {
    gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &glib::Bytes::from_owned(pixels),
        width as usize * 4,
    )
    .upcast()
}
