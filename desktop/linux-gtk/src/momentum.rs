//! Scroll speed and kinetic momentum for panes that handle touchpad
//! scrolling themselves (to apply the scroll-speed setting).
//!
//! GTK's own kinetic deceleration only runs for the scrolled window's
//! controller; a pane that takes the touchpad deltas itself would stop dead
//! when the fingers lift. `Momentum` continues the glide from the lift-off
//! velocity with exponential friction, clamped at the ends (no overshoot or
//! bounce), and is cancelled by the next scroll, click or key.
use gtk::{glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The scroll speed setting as a factor (1.0 is 100%).
pub(super) fn speed() -> f64 {
    crate::fonts::ReadingFont::get().map_or(1.25, |font| font.touchpad_speed())
}

/// Snap a scroll speed (in percent) to the slider's steps: 5% up to 150%,
/// 25% above, so the high end moves in useful increments.
pub(super) fn snap_percent(value: f64) -> f64 {
    let value = value.clamp(MIN_PERCENT, MAX_PERCENT);
    if value <= 150.0 {
        (value / 5.0).round() * 5.0
    } else {
        ((value / 25.0).round() * 25.0).max(150.0)
    }
}

pub(super) const MIN_PERCENT: f64 = 50.0;
pub(super) const MAX_PERCENT: f64 = 500.0;

/// Friction per second: velocity falls to 1/e in 1/FRICTION s, as GTK's
/// kinetic scrolling.
const FRICTION: f64 = 4.0;
/// Below this speed (px/s) the glide ends.
const REST: f64 = 24.0;
/// The fastest glide, so a flick at 500% cannot fly a whole note away.
const MAX_VELOCITY: f64 = 12_000.0;

#[derive(Default)]
pub(super) struct Momentum {
    velocity: Cell<f64>,
    last: Cell<i64>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}

impl Momentum {
    pub(super) fn new() -> Rc<Self> {
        Rc::default()
    }

    pub(super) fn stop(&self) {
        self.velocity.set(0.0);
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }

    /// Glide `step` (which moves the content by a delta and returns false
    /// once it hits an end) from `velocity` px/s, driven by `widget`'s
    /// frame clock.
    pub(super) fn start(
        self: &Rc<Self>,
        widget: &impl IsA<gtk::Widget>,
        velocity: f64,
        step: impl Fn(f64) -> bool + 'static,
    ) {
        self.stop();
        if !velocity.is_finite() || velocity.abs() < REST {
            return;
        }
        self.velocity.set(velocity.clamp(-MAX_VELOCITY, MAX_VELOCITY));
        self.last.set(0);
        let weak = Rc::downgrade(self);
        let id = widget.add_tick_callback(move |_, clock| {
            let Some(momentum) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let now = clock.frame_time();
            let last = momentum.last.replace(now);
            if last == 0 {
                return glib::ControlFlow::Continue;
            }
            let dt = ((now - last) as f64 / 1_000_000.0).clamp(0.0, 0.05);
            let velocity = momentum.velocity.get();
            // Exact integral of v·e^(−kt) over the frame, so the distance
            // does not depend on the frame rate.
            let decay = (-FRICTION * dt).exp();
            let distance = velocity * (1.0 - decay) / FRICTION;
            let next = velocity * decay;
            momentum.velocity.set(next);
            if !step(distance) || next.abs() < REST {
                momentum.velocity.set(0.0);
                momentum.tick.take();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        self.tick.replace(Some(id));
    }
}

/// Move `adjustment` by `delta`, clamped; false once it is at an end.
pub(super) fn nudge(adjustment: &gtk::Adjustment, delta: f64) -> bool {
    let end = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
    let value = (adjustment.value() + delta).clamp(adjustment.lower(), end);
    let moved = (value - adjustment.value()).abs() > 0.01;
    adjustment.set_value(value);
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_snaps_finely_near_100_and_coarsely_above() {
        assert_eq!(snap_percent(97.0), 95.0);
        assert_eq!(snap_percent(123.0), 125.0);
        assert_eq!(snap_percent(160.0), 150.0);
        assert_eq!(snap_percent(190.0), 200.0);
        assert_eq!(snap_percent(437.0), 425.0);
        assert_eq!(snap_percent(900.0), 500.0);
        assert_eq!(snap_percent(10.0), 50.0);
    }
}
