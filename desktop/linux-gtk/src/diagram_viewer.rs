use gtk::prelude::*;
use crate::i18n::tr;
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
        pub refresh_detail: Cell<bool>,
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
        canvas.update_property(&[gtk::accessible::Property::Label(tr("Diagram preview"))]);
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
        // Render at the on-screen size, bounded to a 48 MB bitmap.
        let (width, height) = (width * pixel_ratio, height * pixel_ratio);
        let bound = (12_000_000.0 / (width * height).max(1.0)).sqrt().min(1.0);
        let (width, height) = (width * bound, height * bound);
        if self.imp().image.borrow().as_ref().is_some_and(|image| {
            width <= image.intrinsic_width() as f32 * 1.05
                && height <= image.intrinsic_height() as f32 * 1.05
        }) {
            return;
        }
        if self.imp().rendering_width.get() > 0.0 {
            if self.imp().rendering_width.get() < width {
                self.imp().refresh_detail.set(true);
            }
            return;
        }
        self.imp().rendering_width.set(width);
        let source = source.clone();
        let latest_source = source.clone();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let rendered = gtk::gio::spawn_blocking(move || {
                source.themed(f64::from(width), f64::from(height), 48 * 1024 * 1024, look)
            })
            .await;
            if let Some(canvas) = weak.upgrade() {
                if canvas.imp().rendering_width.get() == width {
                    canvas.imp().rendering_width.set(0.0);
                }
                if let Ok(Some(image)) = rendered {
                    let mut current = canvas.imp().image.borrow_mut();
                    if current
                        .as_ref()
                        .is_some_and(|old| image.width() > old.intrinsic_width())
                    {
                        *current = Some(image.upcast());
                        canvas.queue_draw();
                    }
                }
                if canvas.imp().refresh_detail.replace(false) {
                    canvas.prepare_zoom_texture(&latest_source, look);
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
    // The note's own image: Replace and Remove, as in the Qt viewer.
    edit: Option<Rc<dyn Fn(&'static str)>>,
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
    // The zoom level; the viewer shows it as a percentage like the Qt
    // reader's image viewer rather than with stock spin or slider controls.
    let zoom = gtk::Adjustment::new(1.0, 0.25, 8.0, 0.01, 0.1, 0.0);
    let amount = gtk::Label::new(Some("100%"));
    amount.add_css_class("viewer-zoom");
    amount.update_property(&[gtk::accessible::Property::Label(tr("Diagram zoom"))]);
    let fit = gtk::Button::with_label(tr("Fit"));
    fit.add_css_class("pill");
    fit.set_tooltip_text(Some(tr("Fit to window (Ctrl+0 or double-click)")));
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    controls.add_css_class("viewer-bar");
    controls.add_css_class("viewer-footer");
    controls.append(&amount);
    controls.append(&fit);
    let mut edits = Vec::new();
    if edit.is_some() {
        for (label, action) in [(tr("Replace"), "replace"), (tr("Remove"), "remove")] {
            let button = gtk::Button::with_label(label);
            button.add_css_class("pill");
            controls.append(&button);
            edits.push((button, action));
        }
    }
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    heading.add_css_class("viewer-bar");
    heading.add_css_class("viewer-header");
    let caption = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["viewer-title"])
        .build();
    let close = gtk::Button::with_label(tr("Close"));
    close.add_css_class("pill");
    close.update_property(&[gtk::accessible::Property::Label(tr("Close diagram viewer"))]);
    heading.append(&caption);
    heading.append(&close);
    let focal = Rc::new(Cell::new(None));
    let pinching = Rc::new(Cell::new(false));
    let smooth_scrolling = Rc::new(Cell::new(false));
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
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let scale = zoom.clone();
    let focus = focal.clone();
    let continuous = smooth_scrolling.clone();
    let details = RefCell::new(None::<glib::SourceId>);
    let detail_source = source.clone();
    let surface = canvas.downgrade();
    let panned = canvas.downgrade();
    scroll.connect_scroll(move |controller, dx, dy| {
        let smooth = controller.unit() == gdk::ScrollUnit::Surface;
        let zooming = controller
            .current_event_state()
            .contains(gdk::ModifierType::CONTROL_MASK);
        if smooth && !zooming {
            // Two-finger touchpad movement pans, as in the Qt viewer; pinch
            // or Ctrl+scroll zooms.
            if let Some(canvas) = panned.upgrade() {
                let (x, y) = canvas.imp().pan.get();
                canvas.imp().pan.set((x - dx as f32, y - dy as f32));
                canvas.queue_draw();
            }
            return glib::Propagation::Stop;
        }
        let multiplier = if smooth { 0.006 } else { 0.15 };
        let value = (scale.value() * (-dy * multiplier).exp()).clamp(0.25, 8.0);
        if value != scale.value() {
            focus.set(pointer.get());
            continuous.set(smooth);
            scale.set_value(value);
            continuous.set(false);
            if smooth {
                if let Some(timer) = details.take() {
                    if let Some(active) = glib::MainContext::default().find_source_by_id(&timer) {
                        active.destroy();
                    }
                }
                let target = surface.clone();
                let source = detail_source.clone();
                details.replace(Some(glib::timeout_add_local_once(
                    std::time::Duration::from_millis(140),
                    move || {
                        if let Some(canvas) = target.upgrade() {
                            canvas.prepare_zoom_texture(&source, look);
                        }
                    },
                )));
            }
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
    let touch = pinching.clone();
    drag.connect_drag_update(move |_, dx, dy| {
        if let Some(canvas) = surface.upgrade().filter(|_| !touch.get()) {
            let (x, y) = anchor.get();
            canvas.imp().pan.set((x + dx as f32, y + dy as f32));
            canvas.queue_draw();
        }
    });
    canvas.add_controller(drag);

    let pinch = gtk::GestureZoom::new();
    pinch.set_propagation_phase(gtk::PropagationPhase::Capture);
    let initial_zoom = Rc::new(Cell::new(1.0));
    let baseline = initial_zoom.clone();
    let scale = zoom.clone();
    let surface = canvas.downgrade();
    let touch = pinching.clone();
    pinch.connect_begin(move |gesture, _| {
        if let Some(canvas) = surface.upgrade() {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            touch.set(true);
            let current = canvas.imp().zoom.get();
            baseline.set(current);
            scale.set_value(current);
        }
    });
    let scale = zoom.clone();
    let focus = focal.clone();
    let touch = pinching.clone();
    pinch.connect_scale_changed(move |gesture, gesture_scale| {
        if !gesture_scale.is_finite() || gesture_scale <= 0.0 {
            return;
        }
        let value = (initial_zoom.get() * gesture_scale).clamp(0.25, 8.0);
        if touch.get() && value != scale.value() {
            focus.set(
                gesture
                    .bounding_box_center()
                    .map(|(x, y)| (x as f32, y as f32)),
            );
            scale.set_value(value);
        }
    });
    let finish_pinch = {
        let touch = pinching.clone();
        let surface = canvas.downgrade();
        let source = source.clone();
        move || {
            if touch.replace(false) {
                if let Some(canvas) = surface.upgrade() {
                    canvas.prepare_zoom_texture(&source, look);
                }
            }
        }
    };
    let touch_end = finish_pinch.clone();
    pinch.connect_end(move |_, _| touch_end());
    pinch.connect_cancel(move |_, _| finish_pinch());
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
        if pinching.get() || smooth_scrolling.get() {
            canvas.zoom_at(value, point);
            return;
        }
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

    let keys = gtk::EventControllerKey::new();
    let scale = zoom.clone();
    let reset = fit.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        if !state.contains(gdk::ModifierType::CONTROL_MASK) {
            return glib::Propagation::Proceed;
        }
        match key {
            gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => scale.set_value(scale.value() * 1.25),
            gdk::Key::minus | gdk::Key::KP_Subtract => scale.set_value(scale.value() / 1.25),
            gdk::Key::_0 | gdk::Key::KP_0 => reset.emit_clicked(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.add_css_class("diagram-viewer");
    layout.add_controller(keys);
    layout.append(&heading);
    layout.append(&canvas);
    layout.append(&controls);
    let dismiss = crate::chrome::dialog(root, title, &layout, crate::chrome::DialogSize::Bare, || {});
    if let Some(edit) = edit {
        for (button, action) in edits {
            let dismiss = dismiss.clone();
            let edit = edit.clone();
            button.connect_clicked(move |_| {
                dismiss();
                edit(action);
            });
        }
    }
    close.connect_clicked(move |_| dismiss());
    close.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::subclass::prelude::ObjectSubclassIsExt;

    fn canvas_in(widget: &gtk::Widget) -> Option<Canvas> {
        if let Some(canvas) = widget.downcast_ref::<Canvas>() {
            return Some(canvas.clone());
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(canvas) = canvas_in(&widget) {
                return Some(canvas);
            }
            child = widget.next_sibling();
        }
        None
    }

    #[gtk::test]
    fn rapid_pinch_updates_move_the_canvas_before_the_gesture_ends() {
        let root = gtk::Overlay::new();
        let bytes = glib::Bytes::from_static(&[255, 255, 255, 255]);
        let image = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &bytes, 4);
        let source = crate::assets::Image::Svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#.into(),
        );
        let look = crate::appearance::Skin::media_look(true);
        present(&root, image.upcast(), source, look, "Test zoom", None);
        let canvas = canvas_in(root.upcast_ref()).unwrap();
        let controllers = canvas.observe_controllers();
        let gesture = (0..controllers.n_items())
            .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureZoom>())
            .unwrap();
        gesture.emit_by_name::<()>("begin", &[&None::<gdk::EventSequence>]);
        for amount in [1.12, 1.44, 2.15, 1.38, 3.25] {
            gesture.emit_by_name::<()>("scale-changed", &[&amount]);
            assert!((canvas.imp().zoom.get() - amount).abs() < 0.0001);
        }
        gesture.emit_by_name::<()>("end", &[&None::<gdk::EventSequence>]);
        assert!((canvas.imp().zoom.get() - 3.25).abs() < 0.0001);
    }
}
