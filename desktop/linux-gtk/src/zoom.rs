use crate::{zoom_surface, DocumentWindow};
use crate::i18n::tr;
use gtk::{gio, glib, prelude::*};
use std::cell::Cell;
use std::rc::Rc;

const MIN: f64 = 40.0;
const MAX: f64 = 300.0;
const DEFAULT: f64 = 100.0;

type Origin = (glib::WeakRef<zoom_surface::Surface>, (f64, f64), Option<(f64, f64)>, bool);

pub(super) struct Zoom {
    adjustment: gtk::Adjustment,
    pinching: Cell<bool>,
    /// The surface, focal point, held document anchor and whether to skip the
    /// glide for the next value change (pinch and touchpad deltas).
    origin: std::cell::RefCell<Option<Origin>>,
    /// This note's handlers on the shared adjustment, dropped with the note.
    handlers: std::cell::RefCell<Vec<glib::SignalHandlerId>>,
}

impl Drop for Zoom {
    fn drop(&mut self) {
        for handler in self.handlers.take() {
            self.adjustment.disconnect(handler);
        }
    }
}

thread_local! {
    static SHARED: std::cell::OnceCell<gtk::Adjustment> = const { std::cell::OnceCell::new() };
}

thread_local! {
    static FLAGS: std::cell::RefCell<std::collections::HashMap<&'static str, bool>> = Default::default();
}

/// An opt-in Reading setting, off unless chosen.
fn flag(key: &'static str) -> bool {
    FLAGS.with(|flags| {
        *flags.borrow_mut().entry(key).or_insert_with(|| {
            let file = glib::KeyFile::new();
            let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
            file.boolean("Reading", key).unwrap_or(false)
        })
    })
}

fn set_flag(key: &'static str, on: bool) {
    FLAGS.with(|flags| flags.borrow_mut().insert(key, on));
    crate::fonts::update_settings(|file| file.set_boolean("Reading", key, on));
}

/// Zoom is a PDF's: pure magnification. Opt in to a zoom-out that, once it
/// rests, lays the page out again at the wider width.
pub(super) fn zoom_out_reflows() -> bool {
    flag("ZoomOutReflow")
}

/// A display equation wider than the column scrolls sideways (Left/Right
/// when focused). Opt in to breaking it onto lines instead.
pub(super) fn breaks_equations() -> bool {
    flag("BreakEquations")
}

/// The Reading settings card for the two opt-ins above.
pub(super) fn controls() -> gtk::Box {
    use crate::settings::{card, switch_row};
    let options = card();
    options.append(&switch_row(
        tr("Re-fit the page when zoomed out"),
        Some(tr("Off: zoom magnifies the page like a PDF. On: a zoom below 100% lays the page out again at the wider width once it rests.")),
        zoom_out_reflows(),
        |on| set_flag("ZoomOutReflow", on),
    ));
    options.append(&switch_row(
        tr("Break long equations onto lines"),
        Some(tr("Off: an equation wider than the page scrolls sideways (Left and Right arrows when focused). On: it is broken onto lines that fit.")),
        breaks_equations(),
        |on| set_flag("BreakEquations", on),
    ));
    options
}

/// One reading zoom for every note, like Qt's global `normalZoom`.
fn shared() -> gtk::Adjustment {
    SHARED.with(|slot| {
        slot.get_or_init(|| {
            let file = glib::KeyFile::new();
            let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
            let initial = file
                .double("Reading", "Zoom")
                .ok()
                .filter(|value| (MIN..=MAX).contains(value))
                .unwrap_or(DEFAULT);
            let adjustment = gtk::Adjustment::new(initial, MIN, MAX, 1.0, 10.0, 0.0);
            let pending: Rc<Cell<Option<glib::SourceId>>> = Default::default();
            adjustment.connect_value_changed(move |zoom| {
                if let Some(source) = pending.take() {
                    source.remove();
                }
                let value = zoom.value();
                let slot = pending.clone();
                pending.set(Some(glib::timeout_add_local_once(
                    std::time::Duration::from_millis(700),
                    move || {
                        slot.set(None);
                        crate::fonts::update_settings(|file| file.set_double("Reading", "Zoom", value));
                    },
                )));
            });
            adjustment
        })
        .clone()
    })
}

impl Zoom {
    pub(super) fn new() -> Self {
        Self {
            adjustment: shared(),
            pinching: Cell::new(false),
            origin: std::cell::RefCell::new(None),
            handlers: Default::default(),
        }
    }

    pub(super) fn controls(&self, container: &gtk::Box) {
        let slider = crate::slider::Slider::new(&self.adjustment);
        slider.set_width_request(140);
        slider.set_hexpand(false);
        slider.set_halign(gtk::Align::Center);
        slider.set_valign(gtk::Align::Center);
        slider.add_css_class("content-zoom-slider");
        slider.update_property(&[gtk::accessible::Property::Label(tr("Content zoom"))]);
        let percent = gtk::Entry::builder()
            .text(percentage(&self.adjustment))
            .width_chars(3)
            .max_width_chars(4)
            .max_length(4)
            .valign(gtk::Align::Center)
            .xalign(0.5)
            .css_classes(["content-zoom-percent"])
            .width_request(76)
            .build();
        percent.update_property(&[gtk::accessible::Property::Label(tr("Zoom percentage"))]);
        let target = percent.downgrade();
        let handler = self.adjustment.connect_value_changed(move |zoom| {
            if let Some(target) = target.upgrade() {
                target.set_text(&percentage(zoom));
            }
        });
        self.handlers.borrow_mut().push(handler);
        let zoom = self.adjustment.clone();
        percent.connect_activate(move |entry| update(entry, &zoom));
        let focus = gtk::EventControllerFocus::new();
        let zoom = self.adjustment.clone();
        let target = percent.downgrade();
        focus.connect_leave(move |_| {
            if let Some(entry) = target.upgrade() {
                update(&entry, &zoom);
            }
        });
        percent.add_controller(focus);
        container.append(&slider);
        container.append(&percent);
    }

    pub(super) fn bind(
        &self,
        document: &Rc<crate::DocumentWindow>,
        actions: &gio::SimpleActionGroup,
    ) {
        let target = Rc::downgrade(document);
        let handler = self.adjustment.connect_value_changed(move |zoom| {
            if let Some(document) = target.upgrade() {
                let scale = zoom.value() / DEFAULT;
                let origin = document.zoom.origin.take();
                for surface in [&document.source_viewport, &document.read_viewport] {
                    match &origin {
                        Some((source, focus, anchor, direct))
                            if source.upgrade().as_ref() == Some(surface) =>
                        {
                            if *direct {
                                surface.zoom_now(scale, *focus, *anchor);
                            } else {
                                surface.zoom_to(scale, Some(*focus), *anchor);
                            }
                        }
                        _ if surface.is_mapped() => surface.zoom_centered(scale),
                        _ => surface.zoom_now_unfocused(scale),
                    }
                }
            }
        });
        self.handlers.borrow_mut().push(handler);
        let initial = self.adjustment.value() / DEFAULT;
        if (initial - 1.0).abs() > f64::EPSILON {
            for surface in [&document.source_viewport, &document.read_viewport] {
                surface.zoom_now_unfocused(initial);
            }
        }
        for (name, factor) in [
            ("zoom-in", 1.1),
            ("zoom-out", 1.0 / 1.1),
            ("zoom-reset", 0.0),
        ] {
            let action = gio::SimpleAction::new(name, None);
            let zoom = self.adjustment.clone();
            action.connect_activate(move |_, _| {
                let value = if factor == 0.0 {
                    DEFAULT
                } else {
                    (zoom.value() * factor).round()
                };
                zoom.set_value(value);
            });
            actions.add_action(&action);
        }
        Self::attach_pinch(document, &document.source_viewport);
        Self::attach_pinch(document, &document.read_viewport);
        Self::attach_wheel(document, &document.source_viewport);
        Self::attach_wheel(document, &document.read_viewport);
    }

    /// Ctrl+wheel zooms about the pointer, as Chromium's pinch/ctrl-wheel does in Qt.
    fn attach_wheel(document: &Rc<DocumentWindow>, surface: &zoom_surface::Surface) {
        let input = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        input.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = Rc::downgrade(document);
        let canvas = surface.downgrade();
        input.connect_scroll(move |input, _, dy| {
            if !input
                .current_event_state()
                .contains(gtk::gdk::ModifierType::CONTROL_MASK)
            {
                return glib::Propagation::Proceed;
            }
            let (Some(document), Some(canvas)) = (target.upgrade(), canvas.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            let focus = canvas.pointer().unwrap_or((
                f64::from(canvas.width()) / 2.0,
                f64::from(canvas.height()) / 2.0,
            ));
            let factor = zoom_surface::wheel_factor(input.unit(), dy);
            let value = (document.zoom.adjustment.value() * factor).clamp(MIN, MAX);
            let direct = input.unit() != gtk::gdk::ScrollUnit::Wheel;
            document
                .zoom
                .origin
                .replace(Some((canvas.downgrade(), focus, None, direct)));
            document.zoom.adjustment.set_value(value);
            document.zoom.origin.take();
            glib::Propagation::Stop
        });
        surface.add_controller(input);
    }

    fn attach_pinch(document: &Rc<DocumentWindow>, surface: &zoom_surface::Surface) {
        let state = Rc::new(Cell::new(None::<(f64, (f64, f64))>));
        let gesture = gtk::GestureZoom::new();
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);

        let target = Rc::downgrade(document);
        let canvas = surface.downgrade();
        let start = state.clone();
        gesture.connect_begin(move |gesture, _| {
            let (Some(document), Some(canvas)) = (target.upgrade(), canvas.upgrade()) else {
                return;
            };
            if document.zoom.pinching.replace(true) {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            start.set(Some((
                document.zoom.adjustment.value(),
                canvas.anchor_at(center(gesture, &canvas)),
            )));
        });

        let target = Rc::downgrade(document);
        let canvas = surface.downgrade();
        let tracking = state.clone();
        gesture.connect_scale_changed(move |gesture, amount| {
            let (Some(document), Some(canvas), Some((initial, anchor))) =
                (target.upgrade(), canvas.upgrade(), tracking.get())
            else {
                return;
            };
            if amount.is_finite() && amount > 0.0 {
                let value = (initial * amount).clamp(MIN, MAX);
                document.zoom.origin.replace(Some((
                    canvas.downgrade(),
                    center(gesture, &canvas),
                    Some(anchor),
                    true,
                )));
                document.zoom.adjustment.set_value(value);
                document.zoom.origin.take();
            }
        });

        let target = Rc::downgrade(document);
        let finish = move || {
            if state.take().is_some() {
                if let Some(document) = target.upgrade() {
                    document.zoom.pinching.set(false);
                }
            }
        };
        let end = finish.clone();
        gesture.connect_end(move |_, _| end());
        gesture.connect_cancel(move |_, _| finish());
        surface.add_controller(gesture);
    }
}

fn center(gesture: &gtk::GestureZoom, surface: &zoom_surface::Surface) -> (f64, f64) {
    gesture.bounding_box_center().unwrap_or_else(|| {
        (
            f64::from(surface.width()) / 2.0,
            f64::from(surface.height()) / 2.0,
        )
    })
}

fn percentage(zoom: &gtk::Adjustment) -> String {
    format!("{:.0}%", zoom.value())
}

fn update(entry: &gtk::Entry, zoom: &gtk::Adjustment) {
    let value = entry.text();
    let value = value.trim_end_matches('%');
    if let Ok(value) = value.parse::<u16>() {
        let value = f64::from(value);
        if (MIN..=MAX).contains(&value) {
            zoom.set_value(value);
        }
    }
    entry.set_text(&percentage(zoom));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk;
    use std::io::Write;

    #[gtk::test]
    fn pinch_keeps_the_same_buffer_and_scale_after_release() {
        let app = gtk::Application::builder()
            .application_id("dev.supermd.PinchTest")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "# Testing pinch\n\nWide plain text.").unwrap();
        let host = crate::tabs::open(&app, &gio::File::for_path(file.path()), None).unwrap();
        let note = host.active_document();
        let surface = &note.read_viewport;
        let reading_buffer = note.preview.buffer();
        let controllers = surface.observe_controllers();
        let gesture = (0..controllers.n_items())
            .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureZoom>())
            .unwrap();
        // The reading zoom is shared and saved, so start from whatever the
        // settings hold rather than assuming 100%.
        let base = note.zoom.adjustment.value() / DEFAULT;
        let near = |actual: f64, expected: f64| assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
        gesture.emit_by_name::<()>("begin", &[&None::<gdk::EventSequence>]);
        gesture.emit_by_name::<()>("scale-changed", &[&1.42_f64]);
        near(surface.scale(), base * 1.42);
        assert!(note.font_refresh.borrow().is_none());
        gesture.emit_by_name::<()>("scale-changed", &[&1.88_f64]);
        near(surface.scale(), base * 1.88);
        gesture.emit_by_name::<()>("end", &[&None::<gdk::EventSequence>]);
        near(surface.scale(), base * 1.88);
        assert_eq!(note.preview.buffer(), reading_buffer);
        assert!(note.font_refresh.borrow().is_none());
        assert!(!note.zoom.pinching.get());
        assert!(note.text().starts_with("# Testing pinch"));
        host.window.destroy();
    }
}
