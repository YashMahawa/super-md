use gtk::{glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    f64::consts::FRAC_PI_2,
    rc::Rc,
};

type Bounds = [f64; 4];

pub(super) struct Switcher {
    pub widget: gtk::Overlay,
    row: gtk::Box,
    track: Rc<Track>,
}

struct Track {
    drawing: glib::WeakRef<gtk::DrawingArea>,
    target: glib::WeakRef<gtk::ToggleButton>,
    current: Cell<Option<Bounds>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}

impl Switcher {
    pub(super) fn new() -> Self {
        let widget = gtk::Overlay::new();
        widget.add_css_class("mode-switcher");
        widget.add_css_class("document-mode-switcher");
        widget.set_halign(gtk::Align::Center);
        let drawing = gtk::DrawingArea::new();
        drawing.add_css_class("mode-indicator");
        drawing.set_can_target(false);
        widget.set_child(Some(&drawing));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        widget.add_overlay(&row);
        widget.set_measure_overlay(&row, true);

        let track = Rc::new(Track {
            drawing: drawing.downgrade(),
            target: glib::WeakRef::new(),
            current: Cell::new(None),
            tick: RefCell::new(None),
        });
        let pill = track.clone();
        drawing.set_draw_func(move |area, cairo, available, _| {
            let Some([x, y, width, height]) = pill.current.get().or_else(|| pill.bounds(area))
            else {
                return;
            };
            let left = x.max(0.0);
            let width = (x + width).min(f64::from(available)) - left;
            if width <= 0.0 {
                return;
            }
            let x = left;
            let color = area.color();
            cairo.set_source_rgba(
                color.red().into(),
                color.green().into(),
                color.blue().into(),
                color.alpha().into(),
            );
            let radius = width.min(height) / 2.0;
            cairo.new_sub_path();
            for (corner, (cx, cy)) in [
                (x + width - radius, y + radius),
                (x + width - radius, y + height - radius),
                (x + radius, y + height - radius),
                (x + radius, y + radius),
            ]
            .into_iter()
            .enumerate()
            {
                let angle = corner as f64 * FRAC_PI_2;
                cairo.arc(cx, cy, radius, angle - FRAC_PI_2, angle);
            }
            cairo.close_path();
            let _ = cairo.fill();
        });
        let pill = track.clone();
        drawing.connect_resize(move |_, _, _| pill.stop());
        let pill = track.clone();
        drawing.connect_unmap(move |_| pill.stop());
        Self { widget, row, track }
    }

    pub(super) fn append(&self, button: &gtk::ToggleButton) {
        self.row.append(button);
        if button.is_active() {
            self.track.target.set(Some(button));
        }
        let track = self.track.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                track.select(button);
            }
        });
    }
}

impl Track {
    fn bounds(&self, area: &gtk::DrawingArea) -> Option<Bounds> {
        let button = self.target.upgrade()?;
        let rect = button.compute_bounds(area)?;
        (rect.width() > 0.0 && rect.height() > 0.0).then_some([
            rect.x().into(),
            rect.y().into(),
            rect.width().into(),
            rect.height().into(),
        ])
    }

    fn stop(&self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
        self.current.set(None);
    }

    fn select(self: &Rc<Self>, button: &gtk::ToggleButton) {
        let Some(area) = self.drawing.upgrade() else {
            return;
        };
        let previous = self.current.get().or_else(|| self.bounds(&area));
        self.stop();
        self.target.set(Some(button));
        area.queue_draw();
        let (Some(from), Some(to)) = (previous, self.bounds(&area)) else {
            return;
        };
        if !area.is_mapped() || from == to {
            return;
        }
        let track = self.clone();
        let element = area.downgrade();
        let finish = self.clone();
        self.tick.replace(crate::motion::spring(
            &area,
            0.0,
            1.0,
            move |amount| {
                track.current.set(Some(std::array::from_fn(|index| {
                    from[index] + (to[index] - from[index]) * amount
                })));
                if let Some(area) = element.upgrade() {
                    area.queue_draw();
                }
            },
            move || {
                finish.current.set(None);
                finish.tick.take();
            },
        ));
    }
}
