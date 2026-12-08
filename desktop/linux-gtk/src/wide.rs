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

/// Make `scroller` a wide block. Its child keeps its natural width.
pub(super) fn make(scroller: &gtk::ScrolledWindow) {
    scroller.add_css_class("wide-block");
    scroller.set_hscrollbar_policy(gtk::PolicyType::Automatic);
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
