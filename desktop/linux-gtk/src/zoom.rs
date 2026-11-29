use gtk::{gio, prelude::*};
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
                document.update_reading_appearance(&font, true);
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
    }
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
