use crate::{zoom_surface, DocumentWindow};
use gtk::{gio, graphene, prelude::*};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

const MIN: f64 = 40.0;
const MAX: f64 = 300.0;
const DEFAULT: f64 = 100.0;

pub(super) struct Zoom {
    adjustment: gtk::Adjustment,
    scope: String,
    display: gtk::gdk::Display,
    provider: gtk::CssProvider,
    pinching: Cell<bool>,
}

impl Zoom {
    pub(super) fn new(editor: &gtk::TextView, preview: &gtk::TextView) -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        let scope = format!("note-zoom-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
        for view in [editor, preview] {
            view.add_css_class(&scope);
        }
        let display = editor.display();
        let provider = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
        );
        Self {
            adjustment: gtk::Adjustment::new(DEFAULT, MIN, MAX, 1.0, 10.0, 0.0),
            scope,
            display,
            provider,
            pinching: Cell::new(false),
        }
    }

    pub(super) fn factor(&self) -> f64 {
        self.adjustment.value() / DEFAULT
    }

    pub(super) fn apply(&self, reading_size: f64) {
        let selector = &self.scope;
        let reading = reading_size * self.factor();
        let source = 16.0 * self.factor();
        self.provider.load_from_data(&format!(
            ".{selector}.document-read, .{selector}.document-live, .{selector} .table-cell {{ font-size: {reading}px; }}\n\
             .{selector}.document-source:not(.document-live) {{ font-size: {source}px; }}"
        ));
    }

    pub(super) fn controls(&self, container: &gtk::Box) {
        let slider = gtk::Scale::builder()
            .orientation(gtk::Orientation::Horizontal)
            .adjustment(&self.adjustment)
            .width_request(140)
            .draw_value(false)
            .css_classes(["expressive-slider", "content-zoom-slider"])
            .build();
        slider.update_property(&[gtk::accessible::Property::Label("Content zoom")]);
        let percent = gtk::Entry::builder()
            .text("100%")
            .width_chars(5)
            .max_width_chars(5)
            .max_length(4)
            .valign(gtk::Align::Center)
            .xalign(0.5)
            .css_classes(["content-zoom-percent"])
            .build();
        percent.update_property(&[gtk::accessible::Property::Label("Zoom percentage")]);
        let target = percent.downgrade();
        self.adjustment.connect_value_changed(move |zoom| {
            if let Some(target) = target.upgrade() {
                target.set_text(&percentage(zoom));
            }
        });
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
        self.adjustment.connect_value_changed(move |_| {
            if let (Some(document), Some(font)) =
                (target.upgrade(), crate::fonts::ReadingFont::get())
            {
                if !document.zoom.pinching.get() {
                    document.update_reading_appearance(&font, true);
                }
            }
        });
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
        Self::attach_pinch(document, &document.source_viewport, &document.editor);
        Self::attach_pinch(document, &document.read_viewport, &document.preview);
    }

    fn attach_pinch(
        document: &Rc<DocumentWindow>,
        surface: &zoom_surface::Surface,
        view: &gtk::TextView,
    ) {
        #[derive(Clone, Copy)]
        struct Pinch {
            value: f64,
            origin: (f32, f32),
            current_y: f32,
            offset: i32,
        }
        let state = Rc::new(Cell::new(None::<Pinch>));
        let gesture = gtk::GestureZoom::new();
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = Rc::downgrade(document);
        let canvas = surface.downgrade();
        let content = view.downgrade();
        let start = state.clone();
        gesture.connect_begin(move |gesture, _| {
            let (Some(document), Some(canvas), Some(view)) =
                (target.upgrade(), canvas.upgrade(), content.upgrade())
            else {
                return;
            };
            if document.zoom.pinching.replace(true) {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let (x, y) = center(gesture, &canvas);
            let point = canvas
                .compute_point(&view, &graphene::Point::new(x, y))
                .unwrap_or_else(|| graphene::Point::new(x, y));
            let (bx, by) = view.window_to_buffer_coords(
                gtk::TextWindowType::Widget,
                point.x() as i32,
                point.y() as i32,
            );
            let offset = view
                .iter_at_position(bx, by)
                .map_or_else(|| view.line_at_y(by).0.offset(), |(iter, _)| iter.offset());
            let offset = if view == document.editor {
                document
                    .projection
                    .get()
                    .map_or(offset, |projection| projection.to_source(offset))
            } else {
                offset
            };
            start.set(Some(Pinch {
                value: document.zoom.adjustment.value(),
                origin: (x, y),
                current_y: y,
                offset,
            }));
        });
        let target = Rc::downgrade(document);
        let canvas = surface.downgrade();
        let tracking = state.clone();
        gesture.connect_scale_changed(move |gesture, amount| {
            let (Some(document), Some(canvas), Some(mut touch)) =
                (target.upgrade(), canvas.upgrade(), tracking.get())
            else {
                return;
            };
            if !amount.is_finite() || amount <= 0.0 {
                return;
            }
            let value = (touch.value * amount).clamp(MIN, MAX);
            let ratio = (value / touch.value) as f32;
            let (x, y) = center(gesture, &canvas);
            canvas.transform(Some((
                ratio,
                x - ratio * touch.origin.0,
                y - ratio * touch.origin.1,
            )));
            touch.current_y = y;
            tracking.set(Some(touch));
            document.zoom.adjustment.set_value(value);
        });
        let target = Rc::downgrade(document);
        let canvas = surface.downgrade();
        let content = view.downgrade();
        let finish = move || {
            let Some(touch) = state.take() else { return };
            let Some(document) = target.upgrade() else {
                return;
            };
            document.zoom.pinching.set(false);
            if let (Some(canvas), Some(view)) = (canvas.upgrade(), content.upgrade()) {
                canvas.transform(None);
                if (document.zoom.adjustment.value() - touch.value).abs() > 0.001 {
                    let alignment =
                        f64::from(touch.current_y / canvas.height().max(1) as f32).clamp(0.0, 1.0);
                    document.finish_pinch(&view, touch.offset, alignment);
                }
            }
        };
        let end = finish.clone();
        gesture.connect_end(move |_, _| end());
        gesture.connect_cancel(move |_, _| finish());
        surface.add_controller(gesture);
    }
}

fn center(gesture: &gtk::GestureZoom, surface: &zoom_surface::Surface) -> (f32, f32) {
    gesture.bounding_box_center().map_or(
        (surface.width() as f32 * 0.5, surface.height() as f32 * 0.5),
        |(x, y)| (x as f32, y as f32),
    )
}

impl Drop for Zoom {
    fn drop(&mut self) {
        gtk::style_context_remove_provider_for_display(&self.display, &self.provider);
    }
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
    fn pinch_scales_the_note_before_committing_its_zoom() {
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
        let controllers = surface.observe_controllers();
        let gesture = (0..controllers.n_items())
            .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureZoom>())
            .unwrap();
        gesture.emit_by_name::<()>("begin", &[&None::<gdk::EventSequence>]);
        gesture.emit_by_name::<()>("scale-changed", &[&1.42_f64]);
        assert_eq!(surface.preview_scale(), Some(1.42));
        assert!(note.font_refresh.borrow().is_none());
        gesture.emit_by_name::<()>("scale-changed", &[&1.88_f64]);
        assert_eq!(surface.preview_scale(), Some(1.88));
        gesture.emit_by_name::<()>("end", &[&None::<gdk::EventSequence>]);
        assert_eq!(surface.preview_scale(), None);
        assert_eq!(note.zoom.factor(), 1.88);
        assert!(!note.zoom.pinching.get());
        assert!(note.text().starts_with("# Testing pinch"));
        host.window.destroy();
    }
}
