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
        /// The bitmap holds every pixel its file has: no zoom sharpens it.
        pub(super) full: Cell<bool>,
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
            if top != 0.0 || bottom != 0.0 {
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

    /// Let an inline formula overhang its line by `top`/`bottom` pixels;
    /// a negative value pads its box instead, keeping air around it.
    pub(super) fn set_bleed(&self, top: f64, bottom: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().bleed.set((top, bottom));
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

    /// Release a vector's raster and re-parsable tree (see
    /// `VectorTexture::release`); bitmaps stay.
    pub(super) fn release(&self) -> usize {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().vector.borrow().as_ref().map_or(0, VectorTexture::release)
    }

    /// Memory this drawing holds (bitmap, or vector raster, tree and SVG).
    pub(super) fn cost(&self) -> usize {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let image = self.imp().image.borrow().as_ref().map_or(0, raster_bytes);
        image + self.imp().vector.borrow().as_ref().map_or(0, VectorTexture::cost)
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
        self.imp().full.set(false);
        self.imp().image.replace(Some(texture));
        self.invalidate_contents();
    }

    /// Bitmap pixels per logical pixel; pictures are re-rendered when the
    /// reader needs more than this.
    pub(super) fn density(&self) -> f64 {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self.imp().full.get() && self.imp().image.borrow().is_some() {
            return f64::INFINITY;
        }
        self.imp().density.get()
    }

    /// The bitmap is the file's full resolution (see `density`).
    pub(super) fn mark_full(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().full.set(true);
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

/// Rasters of vectors that are no longer on screen are kept, most recently
/// drawn first, up to this many bytes, so scrolling back is instant; older
/// ones are rasterised again when next drawn. Rasters on screen (held by
/// the last frame) never count against it: they are needed to draw.
const OFF_SCREEN_BYTES: usize = 32 * 1024 * 1024;
/// Once nothing has been drawn for `IDLE`, off-screen rasters are trimmed
/// to this, enough for the screens either side of where the reader is.
const IDLE_BYTES: usize = 12 * 1024 * 1024;
const IDLE: std::time::Duration = std::time::Duration::from_secs(6);

/// `SUPERMD_DEBUG_RASTER_MB` replaces both budgets, to compare them.
fn debug_budget() -> Option<usize> {
    static BUDGET: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        std::env::var("SUPERMD_DEBUG_RASTER_MB").ok().and_then(|mb| mb.parse::<usize>().ok()).map(|mb| mb << 20)
    })
}

fn off_screen_budget() -> usize {
    debug_budget().unwrap_or(OFF_SCREEN_BYTES)
}

fn idle_budget() -> usize {
    debug_budget().unwrap_or(IDLE_BYTES)
}

struct Entry {
    texture: glib::WeakRef<VectorTexture>,
    /// When it was last drawn (glib monotonic µs).
    used: i64,
    bytes: usize,
}

#[derive(Default)]
struct VectorCache {
    /// Bytes of all rasters, on screen or not.
    bytes: usize,
    /// Keyed by the texture's address; an entry leaves when it is disposed.
    entries: std::collections::HashMap<usize, Entry>,
    /// `bytes` after the last eviction, so a screen full of formulas larger
    /// than the budget does not sort the cache on every draw.
    settled_bytes: usize,
    last_draw: i64,
    /// `last_draw` when the idle trim last ran: once per quiet period.
    swept: i64,
    sweep: Option<glib::SourceId>,
}

/// The raster is part of what is on screen: a render node of the last
/// frame holds it besides the cache. Dropping it would free nothing.
fn on_screen(texture: &VectorTexture) -> bool {
    use gtk::subclass::prelude::ObjectSubclassIsExt;
    texture.imp().image.borrow().as_ref().is_some_and(|(raster, _)| raster.ref_count() > 1)
}

/// Drop off-screen rasters, least recently drawn first, until those left
/// take at most `limit` bytes. Returns the bytes freed.
fn evict_off_screen(limit: usize) -> usize {
    use gtk::subclass::prelude::ObjectSubclassIsExt;
    let mut order: Vec<(i64, usize, VectorTexture)> = CACHE.with(|cache| {
        cache
            .borrow()
            .entries
            .values()
            .filter(|entry| entry.bytes > 0)
            .filter_map(|entry| Some((entry.used, entry.bytes, entry.texture.upgrade()?)))
            .collect()
    });
    order.retain(|(_, _, texture)| !on_screen(texture));
    order.sort_unstable_by_key(|(used, _, _)| std::cmp::Reverse(*used));
    let mut kept = 0;
    let mut freed = 0;
    for (_, bytes, texture) in order {
        if kept + bytes <= limit {
            kept += bytes;
            continue;
        }
        if let Some((raster, _)) = texture.imp().image.take() {
            let size = raster_bytes(&raster);
            release(size);
            freed += size;
        }
        if texture.imp().source.borrow().is_some() {
            texture.imp().tree.take();
        }
        CACHE.with(|cache| {
            if let Some(entry) = cache.borrow_mut().entries.get_mut(&key(&texture)) {
                entry.bytes = 0;
            }
        });
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.settled_bytes = cache.bytes;
    });
    freed
}

fn key(texture: &VectorTexture) -> usize {
    texture.as_ptr() as usize
}

fn raster_bytes(texture: &gdk::Texture) -> usize {
    let pixel = if texture.format() == gdk::MemoryFormat::A8 { 1 } else { 4 };
    texture.width() as usize * texture.height() as usize * pixel
}

/// While rasters exist, check every few seconds whether drawing has been
/// idle for `IDLE`; then trim the off-screen rasters to `IDLE_BYTES` and
/// hand freed memory back to the system.
fn schedule_sweep(cache: &mut VectorCache) {
    if cache.sweep.is_some() {
        return;
    }
    cache.sweep = Some(glib::timeout_add_local_full(IDLE / 2, glib::Priority::LOW, || {
        let (idle, settled, empty, over) = CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let idle = glib::monotonic_time() - cache.last_draw >= IDLE.as_micros() as i64;
            let settled = idle && cache.swept != cache.last_draw;
            if settled {
                cache.swept = cache.last_draw;
            }
            (idle, settled, cache.bytes == 0, cache.bytes > idle_budget())
        });
        if empty {
            CACHE.with(|cache| cache.borrow_mut().sweep = None);
            return glib::ControlFlow::Break;
        }
        // Checked on every quiet tick, not once: GTK keeps the render nodes
        // of recently shown lines for a while, and their rasters can only
        // go once it lets them go.
        let freed = if idle && over { evict_off_screen(idle_budget()) } else { 0 };
        if freed > 0 && crate::memory::debugging() {
            eprintln!("memory: dropped {} MB of off-screen vector rasters", freed / (1024 * 1024));
        }
        // Scrolling through a long note frees many small blocks (old
        // rasters, layouts); return those pages once it has settled.
        if settled || freed > 0 {
            crate::memory::trim_soon();
        }
        glib::ControlFlow::Continue
    }));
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
        cache.borrow().entries.values().filter_map(|entry| entry.texture.upgrade()).collect()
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
        /// A formula's SVG: while it is far off screen its parsed tree is
        /// dropped with its raster and parsed again when next drawn.
        pub(super) source: RefCell<Option<std::rc::Rc<str>>>,
        /// The raster is an alpha mask of a one-colour drawing (most
        /// formulas): a quarter of the memory, filled with this colour.
        pub(super) ink: Cell<Option<gdk::RGBA>>,
        /// Estimated heap size of the parsed tree (see `tree_bytes`).
        pub(super) tree_bytes: Cell<usize>,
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
                super::release(super::raster_bytes(&texture));
            }
            super::forget(&self.obj());
        }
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
                match self.ink.get().filter(|_| texture.format() == gdk::MemoryFormat::A8) {
                    Some(ink) => {
                        snapshot.push_mask(gtk::gsk::MaskMode::Alpha);
                        super::draw_texture(snapshot, &texture, width, height);
                        snapshot.pop();
                        let bounds = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
                        snapshot.append_color(&ink, &bounds);
                        snapshot.pop();
                    }
                    None => super::draw_texture(snapshot, &texture, width, height),
                }
            }
        }
    }
}

glib::wrapper! {
    /// An SVG kept as vectors and rasterised on demand at the current
    /// zoom and screen scale, so formulas and diagrams stay sharp.
    pub struct VectorTexture(ObjectSubclass<vector_imp::VectorTexture>) @implements gdk::Paintable;
}

thread_local! {
    /// Rasters made while drawing since the last report: count, total and
    /// longest time (`SUPERMD_DEBUG_MEMORY`), to see what eviction costs.
    static SYNC_RASTERS: std::cell::Cell<(u32, std::time::Duration, std::time::Duration)> =
        const { std::cell::Cell::new((0, std::time::Duration::ZERO, std::time::Duration::ZERO)) };
}

fn note_sync_raster(took: std::time::Duration) {
    SYNC_RASTERS.with(|cell| {
        let (count, total, longest) = cell.get();
        cell.set((count + 1, total + took, longest.max(took)));
    });
}

/// Rasters made while drawing since the last call: count, total and longest ms.
pub(super) fn take_raster_times() -> (u32, f64, f64) {
    let (count, total, longest) = SYNC_RASTERS.with(|cell| cell.take());
    (count, total.as_secs_f64() * 1000.0, longest.as_secs_f64() * 1000.0)
}

/// Raster cache use, for `SUPERMD_DEBUG_MEMORY`: (bytes, rasters, vectors).
pub(super) fn cache_stats() -> (usize, usize, usize) {
    CACHE.with(|cache| {
        let cache = cache.borrow();
        let rasters = cache.entries.values().filter(|entry| entry.bytes > 0).count();
        (cache.bytes, rasters, cache.entries.len())
    })
}

/// A parsed SVG's heap size, roughly: every node, path segment and point,
/// and embedded images. usvg keeps resolved styles and transforms per node,
/// so a node is a few hundred bytes before its geometry.
fn tree_bytes(tree: &usvg::Tree) -> usize {
    fn group(group: &usvg::Group) -> usize {
        group
            .children()
            .iter()
            .map(|node| match node {
                usvg::Node::Group(inner) => 320 + group_bytes(inner),
                usvg::Node::Path(path) => 360 + path.data().len() + path.data().points().len() * 8,
                usvg::Node::Image(image) => {
                    320 + match image.kind() {
                        usvg::ImageKind::JPEG(data)
                        | usvg::ImageKind::PNG(data)
                        | usvg::ImageKind::GIF(data)
                        | usvg::ImageKind::WEBP(data) => data.len(),
                        usvg::ImageKind::SVG(inner) => tree_bytes(inner),
                    }
                }
                usvg::Node::Text(text) => 480 + group_bytes(text.flattened()),
            })
            .sum()
    }
    fn group_bytes(inner: &usvg::Group) -> usize {
        group(inner)
    }
    512 + group(tree.root())
}

fn forget(texture: &VectorTexture) {
    let key = key(texture);
    let _ = CACHE.try_with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut() {
            cache.entries.remove(&key);
        }
    });
}

fn release(bytes: usize) {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.bytes = cache.bytes.saturating_sub(bytes);
        cache.settled_bytes = cache.settled_bytes.min(cache.bytes);
    });
}

impl VectorTexture {
    /// `width`/`height` are the logical size the SVG is laid out at.
    pub(super) fn new(tree: std::rc::Rc<usvg::Tree>, width: f64, height: f64) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let paintable: Self = glib::Object::new();
        let tree = std::rc::Rc::try_unwrap(tree).unwrap_or_else(|shared| (*shared).clone());
        paintable.imp().tree_bytes.set(tree_bytes(&tree));
        paintable.imp().tree.replace(Some(std::sync::Arc::new(tree)));
        paintable.imp().size.set((width.max(1.0), height.max(1.0)));
        paintable
    }

    /// Memory this drawing holds: its raster, its parsed tree and the SVG
    /// kept to parse it again.
    pub(super) fn cost(&self) -> usize {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        imp.image.borrow().as_ref().map_or(0, |(raster, _)| raster_bytes(raster))
            + if imp.tree.borrow().is_some() { imp.tree_bytes.get() } else { 0 }
            + imp.source.borrow().as_ref().map_or(0, |svg| svg.len())
    }

    /// Drop the raster and (when the SVG is kept to parse it again) the
    /// parsed tree, unless the last frame still draws them. Returns the
    /// bytes freed; the drawing comes back on its next draw.
    pub(super) fn release(&self) -> usize {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if on_screen(self) {
            return 0;
        }
        let imp = self.imp();
        let mut freed = 0;
        if let Some((raster, _)) = imp.image.take() {
            let size = raster_bytes(&raster);
            release(size);
            freed += size;
        }
        if imp.source.borrow().is_some() && imp.tree.take().is_some() {
            freed += imp.tree_bytes.get();
        }
        CACHE.with(|cache| {
            if let Some(entry) = cache.borrow_mut().entries.get_mut(&key(self)) {
                entry.bytes = 0;
            }
        });
        freed
    }

    /// Keep the formula's SVG so its parsed tree can be dropped while far
    /// off screen (a long maths note holds thousands of them).
    pub(super) fn keep_source(&self, svg: std::rc::Rc<str>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().source.replace(Some(svg));
    }

    fn store(&self, (texture, ink): (gdk::Texture, Option<gdk::RGBA>), density: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let bytes = raster_bytes(&texture);
        self.imp().ink.set(ink);
        if let Some((old, _)) = self.imp().image.replace(Some((texture, density))) {
            release(raster_bytes(&old));
        }
        CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.bytes += bytes;
            schedule_sweep(&mut cache);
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
        let parsed = imp.tree.borrow().clone();
        let tree = match parsed {
            Some(tree) => tree,
            None => {
                let svg = imp.source.borrow().clone()?;
                let tree = std::sync::Arc::new(usvg::Tree::from_str(&svg, &formula_options()).ok()?);
                imp.tree_bytes.set(tree_bytes(&tree));
                imp.tree.replace(Some(tree.clone()));
                tree
            }
        };
        if small {
            let started = std::time::Instant::now();
            let raster = to_texture(rasterize(&tree, width * density, height * density)?);
            note_sync_raster(started.elapsed());
            let texture = raster.0.clone();
            self.store(raster, density);
            self.touch();
            return Some(texture);
        }
        // Large: keep showing the old bitmap (or a quick low-density one)
        // while a worker renders the sharp one.
        let shown = match current {
            Some((texture, _)) => texture,
            None => {
                let preview = (density * 0.5).max(0.25);
                let started = std::time::Instant::now();
                let raster = to_texture(rasterize(&tree, width * preview, height * preview)?);
                note_sync_raster(started.elapsed());
                let texture = raster.0.clone();
                self.store(raster, preview);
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
        let bytes = self.imp().image.borrow().as_ref().map_or(0, |(texture, _)| raster_bytes(texture));
        let now = glib::monotonic_time();
        let over = CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.last_draw = now;
            let entry = cache.entries.entry(key(self)).or_insert_with(|| Entry {
                texture: self.downgrade(),
                used: now,
                bytes,
            });
            entry.used = now;
            entry.bytes = bytes;
            cache.bytes > off_screen_budget() && cache.bytes > cache.settled_bytes + 4 * 1024 * 1024
        });
        if over {
            evict_off_screen(off_screen_budget());
        }
    }
}

/// How formula SVGs are parsed (as `graphics::formula_paintables` does):
/// they draw glyph outlines and never load external images.
fn formula_options() -> usvg::Options<'static> {
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options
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

/// A texture of premultiplied RGBA pixels; a drawing in one colour (a
/// formula in its ink) becomes an alpha mask plus that colour instead, the
/// same coverage in a quarter of the memory.
fn to_texture((width, height, pixels): (u32, u32, Vec<u8>)) -> (gdk::Texture, Option<gdk::RGBA>) {
    if let Some((alpha, ink)) = one_colour(&pixels) {
        let texture = gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::A8,
            &glib::Bytes::from_owned(alpha),
            width as usize,
        );
        return (texture.upcast(), Some(ink));
    }
    let texture = gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &glib::Bytes::from_owned(pixels),
        width as usize * 4,
    );
    (texture.upcast(), None)
}

/// The coverage and colour of premultiplied RGBA pixels that all share one
/// colour (within rounding), or `None` for anything multicoloured.
fn one_colour(pixels: &[u8]) -> Option<(Vec<u8>, gdk::RGBA)> {
    // The colour from the most opaque pixel, where rounding is least.
    let solid = pixels.chunks_exact(4).max_by_key(|pixel| pixel[3])?;
    if solid[3] == 0 {
        return None;
    }
    let colour = [0, 1, 2].map(|channel| f32::from(solid[channel]) / f32::from(solid[3]));
    let mut alpha = Vec::with_capacity(pixels.len() / 4);
    for pixel in pixels.chunks_exact(4) {
        let a = f32::from(pixel[3]);
        for channel in 0..3 {
            if (f32::from(pixel[channel]) - colour[channel] * a).abs() > 1.5 {
                return None;
            }
        }
        alpha.push(pixel[3]);
    }
    Some((alpha, gdk::RGBA::new(colour[0], colour[1], colour[2], 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formula() -> VectorTexture {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="100"><rect width="400" height="100" fill="black"/></svg>"#;
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap();
        let texture = VectorTexture::new(std::rc::Rc::new(tree), 400.0, 100.0);
        texture.keep_source(svg.into());
        texture
    }

    #[gtk::test]
    fn off_screen_rasters_are_bounded_and_on_screen_ones_kept() {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let textures: Vec<_> = (0..40).map(|_| formula()).collect();
        // 40 one-colour rasters, alpha masks of 400x100 = 40 KB each.
        let mut held = Vec::new();
        for (index, texture) in textures.iter().enumerate() {
            let raster = texture.texture_for(400.0, 100.0).expect("raster");
            if index >= 37 {
                // The last three drawn are still in a frame on screen.
                held.push(raster);
            }
        }
        let per = 400 * 100;
        assert_eq!(cache_stats().0, 40 * per);
        let freed = evict_off_screen(10 * per);
        assert_eq!(freed, 27 * per);
        let (bytes, rasters, _) = cache_stats();
        assert_eq!((bytes, rasters), (13 * per, 13));
        // Kept: the three on screen and the ten most recently drawn others.
        for (index, texture) in textures.iter().enumerate() {
            let kept = texture.imp().image.borrow().is_some();
            assert_eq!(kept, index >= 27, "texture {index}");
            // An evicted formula drops its parsed tree too.
            assert_eq!(texture.imp().tree.borrow().is_some(), kept, "tree {index}");
        }
        // Drawn again later, an evicted one is parsed and rasterised again.
        assert!(textures[0].texture_for(400.0, 100.0).is_some());
        assert!(textures[0].imp().image.borrow().is_some());
        assert!(textures[0].imp().tree.borrow().is_some());
        drop(held);
        drop(textures);
        assert_eq!(cache_stats(), (0, 0, 0), "disposed textures leave the cache");
    }

    #[gtk::test]
    fn one_colour_drawings_become_alpha_masks_of_the_same_coverage() {
        // Premultiplied ink #4060a0 at full, half and no coverage.
        let ink = [0x40u8, 0x60, 0xa0];
        let pixel = |a: u8| {
            let mut out = ink.map(|c| ((f32::from(c) * f32::from(a)) / 255.0).round() as u8).to_vec();
            out.push(a);
            out
        };
        let pixels: Vec<u8> = [255, 128, 0, 17].into_iter().flat_map(pixel).collect();
        let (texture, colour) = to_texture((2, 2, pixels.clone()));
        let colour = colour.expect("one colour");
        assert_eq!(texture.format(), gdk::MemoryFormat::A8);
        assert!((colour.red() - 0x40 as f32 / 255.0).abs() < 0.01);
        assert!((colour.blue() - 0xa0 as f32 / 255.0).abs() < 0.01);
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::A8);
        let (alpha, _) = downloader.download_bytes();
        assert_eq!(&alpha[..], &[255, 128, 0, 17]);
        // A second colour keeps the full RGBA raster.
        let mut mixed = pixels;
        mixed[4..8].copy_from_slice(&[200, 0, 0, 255]);
        let (texture, colour) = to_texture((2, 2, mixed));
        assert!(colour.is_none());
        assert_eq!(texture.format(), gdk::MemoryFormat::R8g8b8a8Premultiplied);
    }
}
