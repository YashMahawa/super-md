//! Material 3 Expressive slider drawn natively (not a styled `GtkScale`),
//! matching the Qt `ExpressiveSlider.qml` exactly: an 18 px rounded track,
//! a fill that stops 6 px before the handle, and a 6 × 32 px handle that
//! becomes 4 × 38 px while pressed.
use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};

const TRACK: f32 = 18.0;
const HANDLE: f32 = 32.0;
const HANDLE_WIDTH: f32 = 6.0;
const PRESSED_WIDTH: f32 = 4.0;
const GAP: f32 = 6.0;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Slider {
        pub(super) adjustment: RefCell<Option<gtk::Adjustment>>,
        pub(super) handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) pressed: Cell<bool>,
        /// Handle width, eased between 4 and 2 px.
        pub(super) width: Cell<f32>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) drag_origin: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Slider {
        const NAME: &'static str = "SuperMdExpressiveSlider";
        type Type = super::Slider;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("expressive-slider");
            class.set_accessible_role(gtk::AccessibleRole::Slider);
        }
    }

    impl ObjectImpl for Slider {
        fn constructed(&self) {
            self.parent_constructed();
            let widget = self.obj();
            widget.set_focusable(true);
            widget.set_focus_on_click(true);
            widget.set_cursor_from_name(Some("pointer"));
            self.width.set(HANDLE_WIDTH);

            let drag = gtk::GestureDrag::new();
            drag.set_button(gdk::BUTTON_PRIMARY);
            let weak = widget.downgrade();
            drag.connect_drag_begin(move |_, x, _| {
                if let Some(slider) = weak.upgrade() {
                    slider.grab_focus();
                    slider.imp().drag_origin.set(x);
                    slider.set_pressed(true);
                    slider.set_from_x(x);
                }
            });
            let weak = widget.downgrade();
            drag.connect_drag_update(move |_, dx, _| {
                if let Some(slider) = weak.upgrade() {
                    slider.set_from_x(slider.imp().drag_origin.get() + dx);
                }
            });
            let weak = widget.downgrade();
            drag.connect_drag_end(move |_, _, _| {
                if let Some(slider) = weak.upgrade() {
                    slider.set_pressed(false);
                }
            });
            widget.add_controller(drag);

            let keys = gtk::EventControllerKey::new();
            let weak = widget.downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(slider) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let adjustment = slider.adjustment();
                let step = if adjustment.step_increment() > 0.0 {
                    adjustment.step_increment()
                } else {
                    (adjustment.upper() - adjustment.lower()) / 100.0
                };
                let page = if adjustment.page_increment() > 0.0 { adjustment.page_increment() } else { step * 10.0 };
                let rtl = slider.direction() == gtk::TextDirection::Rtl;
                let value = adjustment.value();
                let target = match key {
                    gdk::Key::Right | gdk::Key::KP_Right => value + if rtl { -step } else { step },
                    gdk::Key::Left | gdk::Key::KP_Left => value - if rtl { -step } else { step },
                    gdk::Key::Up | gdk::Key::KP_Up => value + step,
                    gdk::Key::Down | gdk::Key::KP_Down => value - step,
                    gdk::Key::Page_Up => value + page,
                    gdk::Key::Page_Down => value - page,
                    gdk::Key::Home => adjustment.lower(),
                    gdk::Key::End => adjustment.upper(),
                    _ => return glib::Propagation::Proceed,
                };
                adjustment.set_value(target.clamp(adjustment.lower(), adjustment.upper()));
                glib::Propagation::Stop
            });
            widget.add_controller(keys);
        }

        fn dispose(&self) {
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
            if let Some(adjustment) = self.adjustment.take() {
                for handler in self.handlers.take() {
                    adjustment.disconnect(handler);
                }
            }
        }
    }

    impl WidgetImpl for Slider {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                // A set width (the zoom bar's 140, as Qt) is also the natural one.
                gtk::Orientation::Horizontal => match self.obj().width_request() {
                    width if width > 0 => (width, width, -1, -1),
                    _ => (48, 200, -1, -1),
                },
                _ => (HANDLE as i32, HANDLE as i32, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }

        fn state_flags_changed(&self, previous: &gtk::StateFlags) {
            self.parent_state_flags_changed(previous);
            self.obj().queue_draw();
        }
    }
}

glib::wrapper! {
    pub struct Slider(ObjectSubclass<imp::Slider>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn fill(snapshot: &gtk::Snapshot, shape: &gsk::RoundedRect, color: &gdk::RGBA) {
    snapshot.push_rounded_clip(shape);
    snapshot.append_color(color, shape.bounds());
    snapshot.pop();
}

impl Slider {
    pub(super) fn new(adjustment: &gtk::Adjustment) -> Self {
        let slider: Self = glib::Object::new();
        slider.set_adjustment(adjustment);
        slider
    }

    pub(super) fn with_range(min: f64, max: f64, step: f64) -> Self {
        Self::new(&gtk::Adjustment::new(min, min, max, step, step * 10.0, 0.0))
    }

    pub(super) fn adjustment(&self) -> gtk::Adjustment {
        self.imp()
            .adjustment
            .borrow()
            .clone()
            .expect("slider adjustment")
    }

    fn set_adjustment(&self, adjustment: &gtk::Adjustment) {
        let weak = self.downgrade();
        let changed = adjustment.connect_value_changed(move |_| {
            if let Some(slider) = weak.upgrade() {
                slider.sync_accessible();
                slider.queue_draw();
            }
        });
        let weak = self.downgrade();
        let ranged = adjustment.connect_changed(move |_| {
            if let Some(slider) = weak.upgrade() {
                slider.sync_accessible();
                slider.queue_draw();
            }
        });
        self.imp().handlers.replace(vec![changed, ranged]);
        self.imp().adjustment.replace(Some(adjustment.clone()));
        self.sync_accessible();
    }

    pub(super) fn value(&self) -> f64 {
        self.adjustment().value()
    }

    pub(super) fn set_value(&self, value: f64) {
        let adjustment = self.adjustment();
        adjustment.set_value(value.clamp(adjustment.lower(), adjustment.upper()));
    }

    pub(super) fn connect_value_changed(&self, callback: impl Fn(&Self) + 'static) {
        let weak = self.downgrade();
        self.adjustment().connect_value_changed(move |_| {
            if let Some(slider) = weak.upgrade() {
                callback(&slider);
            }
        });
    }

    /// The slider with its value shown at the end, formatted to `digits`.
    pub(super) fn labelled(&self, digits: usize, suffix: &'static str) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        self.set_hexpand(true);
        row.append(self);
        let label = gtk::Label::builder()
            .xalign(1.0)
            .width_chars(5)
            .css_classes(["expressive-slider-value", "numeric"])
            .build();
        let format = move |value: f64| format!("{value:.digits$}{suffix}");
        label.set_label(&format(self.value()));
        let target = label.downgrade();
        self.connect_value_changed(move |slider| {
            if let Some(label) = target.upgrade() {
                label.set_label(&format(slider.value()));
            }
        });
        row.append(&label);
        row
    }

    fn sync_accessible(&self) {
        let Some(adjustment) = self.imp().adjustment.borrow().clone() else {
            return;
        };
        self.update_property(&[
            gtk::accessible::Property::ValueMin(adjustment.lower()),
            gtk::accessible::Property::ValueMax(adjustment.upper()),
            gtk::accessible::Property::ValueNow(adjustment.value()),
        ]);
    }

    fn fraction(&self) -> f64 {
        let adjustment = self.adjustment();
        let span = adjustment.upper() - adjustment.lower();
        if span <= 0.0 {
            0.0
        } else {
            ((adjustment.value() - adjustment.lower()) / span).clamp(0.0, 1.0)
        }
    }

    fn set_from_x(&self, x: f64) {
        let width = f64::from(self.width());
        let usable = (width - f64::from(HANDLE_WIDTH)).max(1.0);
        let mut fraction = ((x - f64::from(HANDLE_WIDTH) / 2.0) / usable).clamp(0.0, 1.0);
        if self.direction() == gtk::TextDirection::Rtl {
            fraction = 1.0 - fraction;
        }
        let adjustment = self.adjustment();
        let mut value = adjustment.lower() + fraction * (adjustment.upper() - adjustment.lower());
        let step = adjustment.step_increment();
        if step > 0.0 {
            value = adjustment.lower() + ((value - adjustment.lower()) / step).round() * step;
        }
        adjustment.set_value(value.clamp(adjustment.lower(), adjustment.upper()));
    }

    fn set_pressed(&self, pressed: bool) {
        let imp = self.imp();
        imp.pressed.set(pressed);
        let target = if pressed { PRESSED_WIDTH } else { HANDLE_WIDTH };
        if !crate::motion::enabled(self.upcast_ref()) {
            imp.width.set(target);
            self.queue_draw();
            return;
        }
        if imp.tick.borrow().is_some() {
            return;
        }
        let id = self.add_tick_callback(|slider, _| {
            let imp = slider.imp();
            let target = if imp.pressed.get() { PRESSED_WIDTH } else { HANDLE_WIDTH };
            let current = imp.width.get();
            let next = current + (target - current) * 0.35;
            let done = (next - target).abs() < 0.05;
            imp.width.set(if done { target } else { next });
            slider.queue_draw();
            if done {
                imp.tick.take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        imp.tick.replace(Some(id));
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let width = self.width() as f32;
        let height = self.height() as f32;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        // Exactly the Qt `ExpressiveSlider.qml`: an 18 px fully rounded
        // surface-high track, a primary fill that stops 6 px short of the
        // handle, and a 6 × 32 handle that becomes 4 × 38 while pressed.
        let disabled = !self.is_sensitive();
        let mut active = crate::appearance::Skin::role("primary");
        // The inactive track is a tint of the accent (M3 secondary
        // container), so it stays visible on a tonal settings tile.
        let mut inactive = gdk::RGBA::new(active.red(), active.green(), active.blue(), 0.22);
        if disabled {
            let text = crate::appearance::Skin::role("text");
            active = gdk::RGBA::new(text.red(), text.green(), text.blue(), 0.38);
            inactive = gdk::RGBA::new(text.red(), text.green(), text.blue(), 0.12);
        }
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        let fraction = self.fraction() as f32;
        let handle_width = self.imp().width.get();
        let handle_height = HANDLE + (HANDLE_WIDTH - handle_width) * 3.0;
        let x = fraction * (width - handle_width);
        let x = if rtl { width - handle_width - x } else { x };
        let center = x + handle_width / 2.0;
        let top = ((height - TRACK) / 2.0).round();
        let radius = TRACK / 2.0;
        let whole = gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, top, width, TRACK), radius);
        fill(snapshot, &whole, &inactive);
        let filled = (fraction * width - GAP).max(0.0);
        if filled > 0.5 {
            let start = if rtl { width - filled } else { 0.0 };
            let bar = gsk::RoundedRect::from_rect(graphene::Rect::new(start, top, filled, TRACK), radius.min(filled / 2.0));
            fill(snapshot, &bar, &active);
        }
        let handle_top = ((height - handle_height) / 2.0).round();
        let handle = gsk::RoundedRect::from_rect(
            graphene::Rect::new(x, handle_top, handle_width, handle_height),
            3.0_f32.min(handle_width / 2.0),
        );
        fill(snapshot, &handle, &active);
        if self.state_flags().contains(gtk::StateFlags::FOCUS_VISIBLE) {
            let ring = gsk::RoundedRect::from_rect(
                graphene::Rect::new(center - handle_width / 2.0 - 4.0, handle_top - 2.0, handle_width + 8.0, handle_height + 4.0),
                (handle_width + 8.0) / 2.0,
            );
            let mut color = crate::appearance::Skin::role("text");
            color.set_alpha(0.9);
            snapshot.append_border(&ring, &[2.0; 4], &[color; 4]);
        }
    }
}
