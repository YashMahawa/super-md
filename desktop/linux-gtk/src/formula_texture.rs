use gtk::{gdk, glib, prelude::*};

mod imp {
    use gtk::{gdk, glib, prelude::*, subclass::prelude::*};
    use std::cell::OnceCell;

    #[derive(Default)]
    pub struct FormulaTexture {
        pub(super) image: OnceCell<(gdk::Texture, i32, i32)>,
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
            gdk::PaintableFlags::STATIC_SIZE | gdk::PaintableFlags::STATIC_CONTENTS
        }

        fn intrinsic_width(&self) -> i32 {
            self.image.get().map_or(0, |image| image.1)
        }

        fn intrinsic_height(&self) -> i32 {
            self.image.get().map_or(0, |image| image.2)
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            if let Some((texture, _, _)) = self.image.get() {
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
        paintable.imp().image.set((texture, width, height)).unwrap();
        paintable
    }
}
