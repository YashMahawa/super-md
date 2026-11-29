use gtk::prelude::*;
use gtk::{gdk, glib, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

mod imp {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Canvas {
        pub image: RefCell<Option<gdk::Paintable>>,
        pub aspect: Cell<f32>,
        pub zoom: Cell<f64>,
        pub pan: Cell<(f32, f32)>,
        pub rendering_width: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "SuperMdDiagramCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Canvas {}

    impl WidgetImpl for Canvas {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(image) = self.image.borrow().as_ref().cloned() else {
                return;
            };
            let widget = self.obj();
            let width = widget.width() as f32;
            let height = widget.height() as f32;
            let (w, h) = widget.image_size();
            let (x, y) = self.pan.get();
            snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, width, height));
            snapshot.translate(&graphene::Point::new(
                (width - w) / 2.0 + x,
                (height - h) / 2.0 + y,
            ));
            image.snapshot(snapshot, f64::from(w), f64::from(h));
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Canvas {
    fn new(image: gdk::Paintable) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let canvas: Self = glib::Object::new();
        let size = (
            image.intrinsic_width().max(1),
            image.intrinsic_height().max(1),
        );
        canvas.imp().aspect.set(size.0 as f32 / size.1 as f32);
        canvas.imp().zoom.set(1.0);
        canvas.imp().image.replace(Some(image));
        canvas.set_hexpand(true);
        canvas.set_vexpand(true);
        canvas.set_overflow(gtk::Overflow::Hidden);
        canvas.update_property(&[gtk::accessible::Property::Label("Diagram preview")]);
        canvas
    }

    fn image_size(&self) -> (f32, f32) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let width = (self.width() - 24).max(1) as f32;
        let height = (self.height() - 24).max(1) as f32;
        let aspect = self.imp().aspect.get();
        let height = height.min(width / aspect) * self.imp().zoom.get() as f32;
        (height * aspect, height)
    }

    fn zoom_at(&self, value: f64, focal: (f32, f32)) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let value = value.clamp(0.25, 8.0);
        let ratio = (value / self.imp().zoom.replace(value)) as f32;
        let (x, y) = self.imp().pan.get();
        let dx = focal.0 - self.width() as f32 / 2.0;
        let dy = focal.1 - self.height() as f32 / 2.0;
        self.imp()
            .pan
            .set((dx - (dx - x) * ratio, dy - (dy - y) * ratio));
        self.queue_draw();
    }

    fn fit_animation(&self, value: f64, pan: (f32, f32), progress: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().zoom.set(value.clamp(0.25, 8.0));
        let left = (1.0 - progress) as f32;
        self.imp().pan.set((pan.0 * left, pan.1 * left));
        self.queue_draw();
    }

    fn prepare_zoom_texture(&self, source: &crate::assets::Image, look: crate::assets::Look) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let (width, height) = self.image_size();
        let pixel_ratio = self.scale_factor() as f32;
        let width = (width * pixel_ratio).min(2400.0);
        let height = (height * pixel_ratio).min(2000.0);
        if self.imp().rendering_width.get() >= width
            || self.imp().image.borrow().as_ref().is_some_and(|image| {
                width <= image.intrinsic_width() as f32 * 1.05
                    && height <= image.intrinsic_height() as f32 * 1.05
            })
        {
            return;
        }
        self.imp().rendering_width.set(width);
        let source = source.clone();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let rendered = gtk::gio::spawn_blocking(move || {
                source.themed(f64::from(width), f64::from(height), 20 * 1024 * 1024, look)
            })
            .await;
            if let Some(canvas) = weak.upgrade() {
                if canvas.imp().rendering_width.get() == width {
                    canvas.imp().rendering_width.set(0.0);
                }
                let Ok(Some(image)) = rendered else { return };
                let mut current = canvas.imp().image.borrow_mut();
                if current
                    .as_ref()
                    .is_some_and(|old| image.width() > old.intrinsic_width())
                {
                    *current = Some(image.upcast());
                    canvas.queue_draw();
                }
            }
        });
    }
}

pub(super) fn present(
    root: &gtk::Overlay,
    image: gdk::Paintable,
    source: crate::assets::Image,
    look: crate::assets::Look,
    title: &str,
) {
    use gtk::subclass::prelude::ObjectSubclassIsExt;
    let canvas = Canvas::new(image);
    canvas.add_css_class("diagram-canvas");
    canvas.set_cursor_from_name(Some("grab"));
    let initial = source.clone();
    canvas.add_tick_callback(move |canvas, _| {
        if canvas.width() < 40 || canvas.height() < 40 {
            return glib::ControlFlow::Continue;
        }
        canvas.prepare_zoom_texture(&initial, look);
        glib::ControlFlow::Break
    });
    let zoom = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.25, 8.0, 0.01);
    zoom.set_value(1.0);
    zoom.set_hexpand(true);
    zoom.update_property(&[gtk::accessible::Property::Label("Diagram zoom")]);
    let amount = gtk::Label::new(Some("100%"));
    amount.set_width_chars(5);
    let fit = gtk::Button::with_label("Fit");
    fit.add_css_class("pill");
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    controls.add_css_class("diagram-controls");
    for (icon, label, delta) in [
        ("zoom-out-symbolic", "Zoom out", -0.25),
        ("zoom-in-symbolic", "Zoom in", 0.25),
    ] {
        let button = gtk::Button::from_icon_name(icon);
        button.set_tooltip_text(Some(label));
        button.add_css_class("circular");
        let scale = zoom.clone();
        button.connect_clicked(move |_| scale.set_value(scale.value() + delta));
        controls.append(&button);
    }
    zoom.add_css_class("diagram-zoom");
    zoom.add_css_class("expressive-slider");
    controls.append(&zoom);
    controls.append(&amount);
    controls.append(&fit);
    let focal = Rc::new(Cell::new(None));
    let fitting = Rc::new(Cell::new(false));
    let request_fit = {
        let scale = zoom.clone();
        let fitting = fitting.clone();
        let surface = canvas.downgrade();
        move || {
            if scale.value() == 1.0 {
                if let Some(canvas) = surface.upgrade() {
                    canvas.fit_animation(1.0, (0.0, 0.0), 1.0);
                }
            } else {
                fitting.set(true);
                scale.set_value(1.0);
            }
        }
    };
    let reset = request_fit.clone();
    fit.connect_clicked(move |_| reset());
    let click = gtk::GestureClick::new();
    click.connect_pressed(move |_, count, _, _| {
        if count == 2 {
            request_fit();
        }
    });
    canvas.add_controller(click);
    let pointer = Rc::new(Cell::new(None));
    let motion = gtk::EventControllerMotion::new();
    let position = pointer.clone();
    motion.connect_motion(move |_, x, y| position.set(Some((x as f32, y as f32))));
    let position = pointer.clone();
    motion.connect_enter(move |_, x, y| position.set(Some((x as f32, y as f32))));
    canvas.add_controller(motion);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    let scale = zoom.clone();
    let focus = focal.clone();
    scroll.connect_scroll(move |controller, _, dy| {
        let multiplier = if controller.unit() == gdk::ScrollUnit::Surface {
            0.006
        } else {
            0.15
        };
        let value = (scale.value() * (-dy * multiplier).exp()).clamp(0.25, 8.0);
        if value != scale.value() {
            focus.set(pointer.get());
            scale.set_value(value);
        }
        glib::Propagation::Stop
    });
    canvas.add_controller(scroll);

    let drag = gtk::GestureDrag::new();
    let anchor = Rc::new(Cell::new((0.0, 0.0)));
    let start = anchor.clone();
    let surface = canvas.downgrade();
    drag.connect_drag_begin(move |_, _, _| {
        if let Some(canvas) = surface.upgrade() {
            start.set(canvas.imp().pan.get());
        }
    });
    let surface = canvas.downgrade();
    drag.connect_drag_update(move |_, dx, dy| {
        if let Some(canvas) = surface.upgrade() {
            let (x, y) = anchor.get();
            canvas.imp().pan.set((x + dx as f32, y + dy as f32));
            canvas.queue_draw();
        }
    });
    canvas.add_controller(drag);

    let pinch = gtk::GestureZoom::new();
    let zoom_at_touch = Rc::new(Cell::new(1.0));
    let initial_zoom = zoom_at_touch.clone();
    let scale = zoom.clone();
    pinch.connect_begin(move |_, _| initial_zoom.set(scale.value()));
    let scale = zoom.clone();
    let focus = focal.clone();
    pinch.connect_scale_changed(move |gesture, gesture_scale| {
        let value = (zoom_at_touch.get() * gesture_scale).clamp(0.25, 8.0);
        if value != scale.value() {
            focus.set(
                gesture
                    .bounding_box_center()
                    .map(|(x, y)| (x as f32, y as f32)),
            );
            scale.set_value(value);
        }
    });
    canvas.add_controller(pinch);

    let running = RefCell::new(None::<gtk::TickCallbackId>);
    let surface = canvas.downgrade();
    zoom.connect_value_changed(move |scale| {
        let value = scale.value();
        amount.set_text(&format!("{:.0}%", value * 100.0));
        let Some(canvas) = surface.upgrade() else {
            return;
        };
        if let Some(animation) = running.take() {
            animation.remove();
        }
        let point = focal
            .take()
            .unwrap_or((canvas.width() as f32 * 0.5, canvas.height() as f32 * 0.5));
        let from = canvas.imp().zoom.get();
        let from_pan = canvas.imp().pan.get();
        let reset = fitting.replace(false);
        let weak = canvas.downgrade();
        let rendered = canvas.downgrade();
        let source = source.clone();
        let animation = crate::motion::spring(
            &canvas,
            0.0,
            1.0,
            move |progress| {
                if let Some(canvas) = weak.upgrade() {
                    let current = from + (value - from) * progress;
                    if reset {
                        canvas.fit_animation(current, from_pan, progress);
                    } else {
                        canvas.zoom_at(current, point);
                    }
                }
            },
            move || {
                if let Some(canvas) = rendered.upgrade() {
                    canvas.prepare_zoom_texture(&source, look);
                }
            },
        );
        running.replace(animation);
    });

    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.append(&canvas);
    layout.append(&controls);
    crate::chrome::dialog(root, title, &layout, crate::chrome::DialogSize::Full, || {});
}
