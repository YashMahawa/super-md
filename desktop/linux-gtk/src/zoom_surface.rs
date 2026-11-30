use gtk::{glib, graphene, prelude::*};
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Surface {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) transform: Cell<Option<(f32, f32, f32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Surface {
        const NAME: &'static str = "SuperMdZoomSurface";
        type Type = super::Surface;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for Surface {
        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Surface {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let surface = self.obj();
            if let Some((ratio, x, y)) = self.transform.get() {
                snapshot.push_clip(&graphene::Rect::new(
                    0.0,
                    0.0,
                    surface.width() as f32,
                    surface.height() as f32,
                ));
                snapshot.save();
                snapshot.translate(&graphene::Point::new(x, y));
                snapshot.scale(ratio, ratio);
                surface.snapshot_child(&child, snapshot);
                snapshot.restore();
                snapshot.pop();
            } else {
                surface.snapshot_child(&child, snapshot);
            }
        }
    }
}

glib::wrapper! {
    pub struct Surface(ObjectSubclass<imp::Surface>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Surface {
    pub(super) fn new(child: &impl IsA<gtk::Widget>) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let surface: Self = glib::Object::new();
        surface.set_hexpand(true);
        surface.set_vexpand(true);
        child.set_parent(&surface);
        surface.imp().child.replace(Some(child.clone().upcast()));
        surface
    }

    pub(super) fn transform(&self, transform: Option<(f32, f32, f32)>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().transform.set(transform);
        self.queue_draw();
    }

    #[cfg(test)]
    pub(super) fn preview_scale(&self) -> Option<f32> {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().transform.get().map(|(ratio, _, _)| ratio)
    }
}
