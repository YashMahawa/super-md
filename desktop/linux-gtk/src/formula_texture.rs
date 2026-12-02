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
            self.size.get().1
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            if let Some(vector) = self.vector.borrow().as_ref() {
                vector.snapshot(snapshot, width, height);
                return;
            }
            if let Some(texture) = self.image.borrow().as_ref() {
                texture.snapshot(snapshot, width, height);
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
    if snapped(previous) != snapped(scale) {
        // Only drawn paintables re-rasterise; the rest stay cheap.
        let live: Vec<_> = CACHE.with(|cache| {
            cache.borrow().entries.iter().filter_map(|(weak, _, _)| weak.upgrade()).collect()
        });
        for texture in live {
            texture.invalidate_contents();
        }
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

mod vector_imp {
    use gtk::{gdk, glib, prelude::*, subclass::prelude::*};
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct VectorTexture {
        pub(super) tree: RefCell<Option<std::rc::Rc<resvg::usvg::Tree>>>,
        pub(super) size: Cell<(f64, f64)>,
        pub(super) image: RefCell<Option<(gdk::Texture, f64)>>,
        /// The tree as GSK vector render nodes, recorded on first draw.
        pub(super) node: RefCell<Option<Option<gtk::gsk::RenderNode>>>,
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
            let obj = self.obj();
            if self.node.borrow().is_none() {
                let recorded = self.tree.borrow().as_deref().and_then(crate::vector_render::record);
                self.node.replace(Some(recorded));
            }
            if let (Some(Some(node)), Some(tree)) = (self.node.borrow().as_ref(), self.tree.borrow().as_ref()) {
                // Resolution independent: GSK draws the paths at device scale.
                let size = tree.size();
                let snapshot = snapshot.downcast_ref::<gtk::Snapshot>().unwrap();
                snapshot.save();
                snapshot.push_clip(&gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32));
                snapshot.scale(width as f32 / size.width(), height as f32 / size.height());
                snapshot.append_node(node);
                snapshot.pop();
                snapshot.restore();
                return;
            }
            if let Some(texture) = obj.texture_for(width, height) {
                texture.snapshot(snapshot, width, height);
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
        paintable.imp().tree.replace(Some(tree));
        paintable.imp().size.set((width.max(1.0), height.max(1.0)));
        paintable
    }

    fn texture_for(&self, width: f64, height: f64) -> Option<gdk::Texture> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        let density = snapped(DEVICE_SCALE.with(std::cell::Cell::get));
        let fresh = imp
            .image
            .borrow()
            .as_ref()
            .filter(|(_, at)| (*at - density).abs() < 1e-6)
            .map(|(texture, _)| texture.clone());
        let texture = match fresh {
            Some(texture) => texture,
            None => {
                let tree = imp.tree.borrow().clone()?;
                let texture = rasterize(&tree, width * density, height * density)
                    .or_else(|| imp.image.borrow().as_ref().map(|(texture, _)| texture.clone()))?;
                let bytes = texture.width() as usize * texture.height() as usize * 4;
                if let Some((old, _)) = imp.image.replace(Some((texture.clone(), density))) {
                    release(old.width() as usize * old.height() as usize * 4);
                }
                CACHE.with(|cache| {
                    let mut cache = cache.borrow_mut();
                    cache.bytes += bytes;
                    cache.entries.retain(|(weak, _, _)| weak.upgrade().is_some());
                });
                texture
            }
        };
        self.touch();
        Some(texture)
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

fn rasterize(tree: &usvg::Tree, width: f64, height: f64) -> Option<gdk::Texture> {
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
    let buffer = glib::Bytes::from_owned(pixels.take());
    Some(
        gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &buffer,
            width as usize * 4,
        )
        .upcast(),
    )
}
