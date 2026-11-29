use gtk::{gdk, glib, prelude::*};

mod imp {
    use gtk::{gdk, glib, prelude::*, subclass::prelude::*};
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct FormulaTexture {
        pub(super) image: RefCell<Option<gdk::Texture>>,
        pub(super) size: Cell<(i32, i32)>,
        pub(super) adaptive: Cell<bool>,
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
            if self.adaptive.get() {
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

    pub(super) fn picture(texture: gdk::Texture) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let picture = Self::new(texture, 1.0);
        picture.imp().adaptive.set(true);
        picture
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
        self.imp().image.replace(Some(texture));
        self.invalidate_contents();
    }

    pub(super) fn resize_picture(&self, width: i32, height: i32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        if self.imp().size.replace((width, height)) != (width, height) {
            self.invalidate_size();
        }
    }
}
