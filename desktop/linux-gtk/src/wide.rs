//! Wide blocks (display maths that cannot break, tables whose columns
//! cannot fit): never clipped or shrunk. Code wraps instead, and a display
//! formula breaks onto lines where it can (`math_wrap`). Each wide block
//! scrolls sideways on its own: a horizontal (or Shift+wheel) scroll moves
//! just that block while a vertical one still scrolls the page,
//! Left/Right/Home/End pan the block that is focused (or, in a read-only
//! view, hovered), and edge fades show there is more.
use gtk::{gdk, glib, prelude::*};
use std::cell::RefCell;

thread_local! {
    static HOVERED: RefCell<glib::WeakRef<gtk::ScrolledWindow>> = RefCell::new(glib::WeakRef::new());
}

/// How far the content fades out at an edge with more beyond it.
const FADE: f32 = 28.0;
/// Room under an overflowing block for its scroll indicator.
const ROOM: i32 = 9;
/// The ‹ › buttons' size.
const ARROW: i32 = 28;
/// The indicator's thickness.
const BAR: f32 = 3.0;
/// How long the indicator stays after the last hover, focus or scroll.
const LINGER: std::time::Duration = std::time::Duration::from_millis(1000);

mod imp {
    use gtk::{glib, graphene, gsk, prelude::*, subclass::prelude::*};
    use std::cell::{Cell, RefCell};
    use std::time::Instant;

    /// A wide block's content, faded out toward an edge that has more
    /// beyond it: an alpha mask, so it blends into whatever is behind
    /// (page, callout, table cell) and never paints a colour on top. Under
    /// an overflowing block, a slim bar shows how far it is scrolled.
    #[derive(Default)]
    pub struct Fade {
        pub(super) adjustment: RefCell<Option<gtk::Adjustment>>,
        pub(super) overflowing: Cell<bool>,
        /// The indicator's opacity now, and when it was last asked for.
        pub(super) shown: Cell<f32>,
        pub(super) poked: Cell<Option<Instant>>,
        pub(super) held: Cell<bool>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        /// ‹ and › at the edges that have more, to step sideways by click.
        pub(super) arrows: RefCell<Option<(gtk::Button, gtk::Button)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Fade {
        const NAME: &'static str = "SmdWideFade";
        type Type = super::Fade;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Fade {
        fn dispose(&self) {
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Fade {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.obj().first_child() else { return (0, 0, -1, -1) };
            let room = if self.overflowing.get() { super::ROOM } else { 0 };
            match orientation {
                gtk::Orientation::Vertical => {
                    let (min, nat, _, _) = child.measure(orientation, for_size);
                    (min + room, nat + room, -1, -1)
                }
                _ => {
                    let (min, nat, _, _) = child.measure(orientation, (for_size - room).max(-1));
                    (min, nat, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            if let Some(child) = self.obj().first_child() {
                let room = if self.overflowing.get() { super::ROOM } else { 0 };
                child.allocate(width, (height - room).max(0), -1, None);
            }
            if let (Some((back, forward)), Some(adjustment)) = (self.arrows.borrow().as_ref(), self.adjustment.borrow().as_ref()) {
                let (value, page, upper) = (adjustment.value(), adjustment.page_size(), adjustment.upper());
                let overflowing = self.overflowing.get() && page > 0.0;
                let size = super::ARROW;
                let y = ((height - if overflowing { super::ROOM } else { 0 } - size) / 2).max(0);
                for (button, more, x) in [
                    (back, value > 0.5, value as i32 + 2),
                    (forward, value < upper - page - 0.5, (value + page) as i32 - size - 2),
                ] {
                    let show = overflowing && more;
                    if button.is_visible() != show {
                        button.set_visible(show);
                    }
                    if show {
                        button.measure(gtk::Orientation::Horizontal, -1);
                        let at = gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32));
                        button.allocate(size, size, -1, Some(at));
                    }
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let fade = self.obj();
            let Some(child) = fade.first_child() else { return };
            let Some(adjustment) = self.adjustment.borrow().clone() else {
                fade.snapshot_child(&child, snapshot);
                return;
            };
            let (value, page, upper) = (adjustment.value() as f32, adjustment.page_size() as f32, adjustment.upper() as f32);
            let end = upper - page;
            // Each fade grows in over the first FADE pixels scrolled from
            // its end, so it appears and leaves smoothly at the start and
            // the end instead of switching.
            let left = (value / super::FADE).clamp(0.0, 1.0);
            let right = ((end - value) / super::FADE).clamp(0.0, 1.0);
            let height = child.height() as f32;
            if page <= 0.0 || (left <= 0.0 && right <= 0.0) {
                fade.snapshot_child(&child, snapshot);
            } else {
                let reach = (super::FADE / page).min(0.5);
                let opaque = gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
                let at = |offset: f32, strength: f32| gsk::ColorStop::new(offset, gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 1.0 - strength));
                snapshot.push_mask(gsk::MaskMode::Alpha);
                snapshot.append_linear_gradient(
                    &graphene::Rect::new(value, 0.0, page, height),
                    &graphene::Point::new(value, 0.0),
                    &graphene::Point::new(value + page, 0.0),
                    &[at(0.0, left), gsk::ColorStop::new(reach, opaque), gsk::ColorStop::new(1.0 - reach, opaque), at(1.0, right)],
                );
                snapshot.pop();
                fade.snapshot_child(&child, snapshot);
                snapshot.pop();
            }
            let shown = self.shown.get();
            if self.overflowing.get() && shown > 0.0 && upper > 0.0 {
                // Its length is the share of the block in view, its place
                // how far the block is scrolled.
                let length = (page * page / upper).max(24.0);
                let x = value + (page - length) * if end > 0.0 { value / end } else { 0.0 };
                let y = height + (super::ROOM as f32 - super::BAR) / 2.0;
                // The accent, so it never reads as a table rule.
                let color = crate::appearance::Skin::role("primary");
                let bar = gsk::RoundedRect::from_rect(graphene::Rect::new(x, y, length, super::BAR), super::BAR / 2.0);
                snapshot.push_rounded_clip(&bar);
                snapshot.append_color(&gtk::gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.6 * shown), bar.bounds());
                snapshot.pop();
            }
            if let Some((back, forward)) = self.arrows.borrow().as_ref() {
                for button in [back, forward] {
                    if button.is_visible() {
                        fade.snapshot_child(button, snapshot);
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Fade(ObjectSubclass<imp::Fade>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Fade {
    fn adjustment_changed(&self) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        let Some(adjustment) = imp.adjustment.borrow().clone() else { return };
        let overflowing = adjustment.upper() - adjustment.page_size() > 0.5;
        if imp.overflowing.replace(overflowing) != overflowing {
            self.queue_resize();
        }
        self.queue_draw();
    }

    /// Show the indicator now; it fades out after `LINGER` unless `hold`
    /// keeps it (while hovered or focused).
    fn poke(&self, hold: Option<bool>) {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let imp = self.imp();
        if !imp.overflowing.get() {
            return;
        }
        if let Some(hold) = hold {
            imp.held.set(hold);
        }
        imp.poked.set(Some(std::time::Instant::now()));
        if imp.tick.borrow().is_some() {
            return;
        }
        let tick = self.add_tick_callback(|fade, _| {
            let imp = fade.imp();
            let animate = crate::appearance::motion()
                && gtk::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations());
            let lingering = imp.held.get() || imp.poked.get().is_some_and(|at| at.elapsed() < LINGER);
            let target = if lingering { 1.0 } else { 0.0 };
            // About 120 ms in and 250 ms out; reduced motion switches.
            let step = if !animate { 1.0 } else if lingering { 0.14 } else { 0.07 };
            let now = imp.shown.get();
            let next = if now < target { (now + step).min(target) } else { (now - step).max(target) };
            if next != now {
                imp.shown.set(next);
                fade.queue_draw();
            }
            if next == 0.0 && !lingering {
                imp.tick.take();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        imp.tick.replace(Some(tick));
    }
}

/// The content of a wide block's scroller, under its edge fades.
pub(super) fn content(scroller: &gtk::ScrolledWindow) -> Option<gtk::Widget> {
    let child = scroller.child()?;
    let child = match child.downcast::<gtk::Viewport>() {
        Ok(viewport) => viewport.child()?,
        Err(child) => child,
    };
    match child.downcast::<Fade>() {
        Ok(fade) => fade.first_child(),
        Err(child) => Some(child),
    }
}

/// Make `scroller` a wide block. Its child keeps its natural width.
pub(super) fn make(scroller: &gtk::ScrolledWindow) {
    scroller.add_css_class("wide-block");
    // A non-scrollable child sits in a viewport the scroller made.
    let content = scroller.child().and_then(|child| match child.downcast::<gtk::Viewport>() {
        Ok(viewport) => {
            let inner = viewport.child();
            viewport.set_child(None::<&gtk::Widget>);
            inner
        }
        Err(child) => Some(child),
    });
    if let Some(child) = content {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        scroller.set_child(None::<&gtk::Widget>);
        let fade: Fade = glib::Object::new();
        child.set_parent(&fade);
        let adjustment = scroller.hadjustment();
        let weak = fade.downgrade();
        adjustment.connect_value_changed(move |_| {
            if let Some(fade) = weak.upgrade() {
                // The arrows stay at the visible edges.
                fade.queue_allocate();
                fade.queue_draw();
                fade.poke(None);
            }
        });
        let weak = fade.downgrade();
        adjustment.connect_changed(move |_| {
            if let Some(fade) = weak.upgrade() {
                fade.adjustment_changed();
            }
        });
        // ‹ › step the block sideways (in Read the page passes clicks on:
        // `step_cards::open_click` finds any anchored button).
        let arrow = |label: &str, tip: &str, direction: f64| {
            let button = gtk::Button::with_label(label);
            button.add_css_class("wide-arrow");
            button.set_focus_on_click(false);
            button.set_can_focus(false);
            button.set_visible(false);
            crate::glass::tip(&button, tip);
            button.update_property(&[gtk::accessible::Property::Label(tip)]);
            let adjustment = adjustment.clone();
            button.connect_clicked(move |_| {
                let step = (adjustment.page_size() * 0.8).max(40.0) * direction;
                adjustment.set_value((adjustment.value() + step).clamp(0.0, adjustment.upper() - adjustment.page_size()));
            });
            button.set_parent(&fade);
            button
        };
        let back = arrow("‹", crate::i18n::tr("Scroll left"), -1.0);
        let forward = arrow("›", crate::i18n::tr("Scroll right"), 1.0);
        fade.imp().arrows.replace(Some((back, forward)));
        fade.imp().adjustment.replace(Some(adjustment));
        scroller.set_child(Some(&fade));
        // The block's own indicator replaces GTK's scrollbar.
        scroller.set_hscrollbar_policy(gtk::PolicyType::External);
        let pointer = gtk::EventControllerMotion::new();
        let weak = fade.downgrade();
        pointer.connect_enter(move |_, _, _| if let Some(fade) = weak.upgrade() { fade.poke(Some(true)) });
        let weak = fade.downgrade();
        pointer.connect_motion(move |_, _, _| if let Some(fade) = weak.upgrade() { fade.poke(None) });
        let weak = fade.downgrade();
        pointer.connect_leave(move |_| if let Some(fade) = weak.upgrade() { fade.poke(Some(false)) });
        scroller.add_controller(pointer);
        let focus = gtk::EventControllerFocus::new();
        let weak = fade.downgrade();
        focus.connect_enter(move |_| if let Some(fade) = weak.upgrade() { fade.poke(Some(true)) });
        let weak = fade.downgrade();
        focus.connect_leave(move |_| if let Some(fade) = weak.upgrade() { fade.poke(Some(false)) });
        scroller.add_controller(focus);
        // Dragging along the indicator's strip scrolls the block.
        let drag = gtk::GestureDrag::new();
        let start = std::rc::Rc::new(std::cell::Cell::new(None::<f64>));
        let (weak, origin) = (fade.downgrade(), start.clone());
        drag.connect_drag_begin(move |gesture, _, y| {
            use gtk::subclass::prelude::ObjectSubclassIsExt;
            let Some(fade) = weak.upgrade() else { return };
            let on_strip = fade.imp().overflowing.get() && y >= f64::from(fade.height() - ROOM);
            let adjustment = fade.imp().adjustment.borrow().clone();
            match adjustment.filter(|_| on_strip) {
                Some(adjustment) => {
                    origin.set(Some(adjustment.value()));
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    fade.poke(Some(true));
                }
                None => {
                    origin.set(None);
                    gesture.set_state(gtk::EventSequenceState::Denied);
                }
            }
        });
        let (weak, origin) = (fade.downgrade(), start.clone());
        drag.connect_drag_update(move |_, dx, _| {
            use gtk::subclass::prelude::ObjectSubclassIsExt;
            let (Some(fade), Some(from)) = (weak.upgrade(), origin.get()) else { return };
            let adjustment = fade.imp().adjustment.borrow().clone();
            if let Some(adjustment) = adjustment {
                // The bar moves with the pointer: content moves by its ratio.
                let ratio = adjustment.upper() / adjustment.page_size().max(1.0);
                adjustment.set_value((from + dx * ratio).clamp(0.0, adjustment.upper() - adjustment.page_size()));
            }
        });
        let weak = fade.downgrade();
        drag.connect_drag_end(move |_, _, _| if let Some(fade) = weak.upgrade() { fade.poke(Some(false)) });
        fade.add_controller(drag);
    }
    if scroller.hscrollbar_policy() != gtk::PolicyType::External {
        scroller.set_hscrollbar_policy(gtk::PolicyType::Automatic);
    }
    scroller.set_vscrollbar_policy(gtk::PolicyType::Never);
    scroller.set_overlay_scrolling(true);
    scroller.set_focusable(true);
    scroller.update_property(&[gtk::accessible::Property::Description(
        "Scrolls sideways: Left and Right arrow keys, Home and End",
    )]);
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(|controller, key, _, state| {
        let panned = controller
            .widget()
            .and_downcast::<gtk::ScrolledWindow>()
            .is_some_and(|scroller| pan(&scroller, key, state));
        if panned {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    scroller.add_controller(keys);
    let hover = gtk::EventControllerMotion::new();
    hover.connect_enter(|controller, _, _| {
        if let Some(scroller) = controller.widget().and_downcast::<gtk::ScrolledWindow>() {
            HOVERED.with(|cell| cell.borrow().set(Some(&scroller)));
        }
    });
    hover.connect_leave(|controller| {
        HOVERED.with(|cell| {
            let hovered = cell.borrow().upgrade();
            if hovered.is_some() && hovered.as_ref().map(|it| it.upcast_ref::<gtk::Widget>()) == controller.widget().as_ref() {
                cell.borrow().set(None);
            }
        });
    });
    scroller.add_controller(hover);
    // A vertical scroll over the block scrolls the page, even while the
    // block itself can scroll sideways (GTK would otherwise keep it).
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    wheel.connect_scroll(|controller, dx, dy| {
        let Some(scroller) = controller.widget().and_downcast::<gtk::ScrolledWindow>() else {
            return glib::Propagation::Proceed;
        };
        let shifted = controller.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
        if shifted || dx.abs() >= dy.abs() || !overflows(&scroller) {
            // Sideways: the block's own scrolling (GTK maps Shift+wheel).
            // A block that fits lets the page have everything.
            return glib::Propagation::Proceed;
        }
        let Some(page) = scroller
            .parent()
            .and_then(|parent| parent.ancestor(gtk::ScrolledWindow::static_type()))
            .and_downcast::<gtk::ScrolledWindow>()
        else {
            return glib::Propagation::Proceed;
        };
        let adjustment = page.vadjustment();
        let step = match controller.unit() {
            gdk::ScrollUnit::Surface => dy,
            _ => dy * adjustment.page_size().powf(2.0 / 3.0),
        };
        adjustment.set_value(adjustment.value() + step);
        glib::Propagation::Stop
    });
    scroller.add_controller(wheel);
}

/// Whether `scroller`'s content is wider than the scroller.
pub(super) fn overflows(scroller: &gtk::ScrolledWindow) -> bool {
    let adjustment = scroller.hadjustment();
    adjustment.upper() - adjustment.page_size() > 0.5
}

/// Pan `scroller` for an arrow, Home or End key; false for any other key,
/// a modifier, or a block that fits.
pub(super) fn pan(scroller: &gtk::ScrolledWindow, key: gdk::Key, state: gdk::ModifierType) -> bool {
    if state.intersects(
        gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::SUPER_MASK,
    ) || !overflows(scroller)
    {
        return false;
    }
    let adjustment = scroller.hadjustment();
    let end = adjustment.upper() - adjustment.page_size();
    let step = (adjustment.page_size() * 0.2).clamp(40.0, 160.0);
    let next = match key {
        gdk::Key::Left | gdk::Key::KP_Left => adjustment.value() - step,
        gdk::Key::Right | gdk::Key::KP_Right => adjustment.value() + step,
        gdk::Key::Home | gdk::Key::KP_Home => 0.0,
        gdk::Key::End | gdk::Key::KP_End => end,
        _ => return false,
    };
    adjustment.set_value(next.clamp(0.0, end));
    true
}

/// Pan the hovered wide block inside `view` (for a read-only view, whose
/// arrow keys move no caret).
pub(super) fn pan_hovered(view: &gtk::Widget, key: gdk::Key, state: gdk::ModifierType) -> bool {
    let Some(scroller) = HOVERED.with(|cell| cell.borrow().upgrade()) else {
        return false;
    };
    scroller.is_mapped() && scroller.is_ancestor(view) && pan(&scroller, key, state)
}

/// Let a read-only `view` pan the wide block under the pointer with the
/// arrow keys.
pub(super) fn keys_pan_hovered(view: &gtk::TextView) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(|controller, key, _, state| {
        let Some(view) = controller.widget().and_downcast::<gtk::TextView>() else {
            return glib::Propagation::Proceed;
        };
        if !view.is_editable() && pan_hovered(view.upcast_ref(), key, state) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    view.add_controller(keys);
}

#[cfg(test)]
mod tests {
    use gtk::prelude::*;

    /// A wide block keeps its content's full width and scrolls to all of it.
    pub(crate) fn wide_scroller(content: i32, column: i32) -> gtk::ScrolledWindow {
        let child = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        child.set_size_request(content, 40);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&child)
            .propagate_natural_height(true)
            .build();
        super::make(&scroller);
        scroller.set_size_request(column, -1);
        scroller
    }

    #[gtk::test]
    fn a_wide_block_scrolls_to_its_full_width_and_pans_with_keys() {
        let scroller = wide_scroller(1200, 400);
        let window = gtk::Window::new();
        window.set_child(Some(&scroller));
        window.set_default_size(400, 200);
        window.present();
        let context = gtk::glib::MainContext::default();
        let start = std::time::Instant::now();
        while !super::overflows(&scroller) && start.elapsed() < std::time::Duration::from_secs(5) {
            context.iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let adjustment = scroller.hadjustment();
        assert!(adjustment.upper() >= 1200.0, "content width kept: {}", adjustment.upper());
        assert!(super::pan(&scroller, gtk::gdk::Key::End, gtk::gdk::ModifierType::empty()));
        assert_eq!(adjustment.value(), adjustment.upper() - adjustment.page_size());
        assert!(super::pan(&scroller, gtk::gdk::Key::Left, gtk::gdk::ModifierType::empty()));
        assert!(adjustment.value() < adjustment.upper() - adjustment.page_size());
        assert!(super::pan(&scroller, gtk::gdk::Key::Home, gtk::gdk::ModifierType::empty()));
        assert_eq!(adjustment.value(), 0.0);
        // Modified arrows are left to the page.
        assert!(!super::pan(&scroller, gtk::gdk::Key::Right, gtk::gdk::ModifierType::CONTROL_MASK));
        window.destroy();
    }
}
