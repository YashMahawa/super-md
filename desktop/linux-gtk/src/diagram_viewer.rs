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
            let (x, y) = widget.clamp_pan(self.pan.get());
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

    fn clamp_pan(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let (width, height) = self.image_size();
        let x_limit = ((width - self.width() as f32) / 2.0).max(0.0);
        let y_limit = ((height - self.height() as f32) / 2.0).max(0.0);
        (x.clamp(-x_limit, x_limit), y.clamp(-y_limit, y_limit))
    }

    fn set_zoom(&self, value: f64) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        self.imp().zoom.set(value.clamp(0.5, 3.0));
        self.imp().pan.set(self.clamp_pan(self.imp().pan.get()));
        self.queue_draw();
    }

    fn prepare_zoom_texture(&self, svg: &str) {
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
        let source = svg.to_owned();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let rendered = gtk::gio::spawn_blocking(move || {
                crate::graphics::raster_texture(
                    &source,
                    f64::from(width),
                    f64::from(height),
                    true,
                    20 * 1024 * 1024,
                )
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

pub(super) fn present(root: &gtk::Overlay, image: gdk::Paintable, svg: Rc<str>) {
    use gtk::subclass::prelude::ObjectSubclassIsExt;
    let canvas = Canvas::new(image);
    canvas.add_css_class("diagram-canvas");
    canvas.set_cursor_from_name(Some("grab"));
    let source = svg.clone();
    canvas.add_tick_callback(move |canvas, _| {
        if canvas.width() < 40 || canvas.height() < 40 {
            return glib::ControlFlow::Continue;
        }
        canvas.prepare_zoom_texture(&source);
        glib::ControlFlow::Break
    });
    let zoom = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.5, 3.0, 0.05);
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
    controls.append(&zoom);
    controls.append(&amount);
    controls.append(&fit);
    let scale = zoom.clone();
    fit.connect_clicked(move |_| scale.set_value(1.0));
    let click = gtk::GestureClick::new();
    let scale = zoom.clone();
    click.connect_pressed(move |_, count, _, _| {
        if count == 2 {
            scale.set_value(1.0);
        }
    });
    canvas.add_controller(click);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    let scale = zoom.clone();
    scroll.connect_scroll(move |_, _, dy| {
        scale.set_value(scale.value() * (-dy * 0.12).exp());
        glib::Propagation::Stop
    });
    canvas.add_controller(scroll);

    let drag = gtk::GestureDrag::new();
    let anchor = Rc::new(Cell::new((0.0, 0.0)));
    let start = anchor.clone();
    let surface = canvas.downgrade();
    drag.connect_drag_begin(move |_, _, _| {
        if let Some(canvas) = surface.upgrade() {
            start.set(canvas.clamp_pan(canvas.imp().pan.get()));
        }
    });
    let surface = canvas.downgrade();
    drag.connect_drag_update(move |_, dx, dy| {
        if let Some(canvas) = surface.upgrade() {
            let (x, y) = anchor.get();
            canvas
                .imp()
                .pan
                .set(canvas.clamp_pan((x + dx as f32, y + dy as f32)));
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
    pinch.connect_scale_changed(move |_, gesture_scale| {
        scale.set_value(zoom_at_touch.get() * gesture_scale)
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
        let weak = canvas.downgrade();
        let rendered = canvas.downgrade();
        let svg = svg.clone();
        let animation = crate::motion::spring(
            &canvas,
            canvas.imp().zoom.get(),
            value,
            move |value| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.set_zoom(value);
                }
            },
            move || {
                if let Some(canvas) = rendered.upgrade() {
                    canvas.prepare_zoom_texture(&svg);
                }
            },
        );
        running.replace(animation);
    });

    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.append(&canvas);
    layout.append(&controls);
    crate::chrome::dialog(
        root,
        "Diagram",
        &layout,
        crate::chrome::DialogSize::Full,
        || {},
    );
}
