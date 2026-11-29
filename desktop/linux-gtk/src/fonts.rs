use gtk::prelude::*;
use gtk::{gio, glib, pango};
use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

const DEFAULT_SIZE: f64 = 18.0;

thread_local! {
    static PREFERENCES: OnceCell<Rc<ReadingFont>> = const { OnceCell::new() };
}

#[derive(Clone)]
struct Font {
    family: Option<String>,
    size: f64,
}

pub(super) struct ReadingFont {
    current: RefCell<Font>,
    provider: gtk::CssProvider,
    path: PathBuf,
}

impl ReadingFont {
    pub(super) fn get() -> Option<Rc<Self>> {
        let display = gtk::gdk::Display::default()?;
        PREFERENCES.with(|settings| Some(settings.get_or_init(|| Self::install(&display)).clone()))
    }

    fn install(display: &gtk::gdk::Display) -> Rc<Self> {
        let path = glib::user_config_dir().join("super-md/native-gtk.ini");
        let file = glib::KeyFile::new();
        let _ = file.load_from_file(&path, glib::KeyFileFlags::NONE);
        let current = Font {
            family: file
                .string("Reading", "FontFamily")
                .ok()
                .filter(|family| !family.is_empty())
                .map(|family| family.to_string()),
            size: file
                .double("Reading", "FontSize")
                .ok()
                .filter(|size| (12.0..=38.0).contains(size))
                .unwrap_or(DEFAULT_SIZE),
        };
        let fonts = Rc::new(Self {
            current: RefCell::new(current),
            provider: gtk::CssProvider::new(),
            path,
        });
        gtk::style_context_add_provider_for_display(
            display,
            &fonts.provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        fonts.apply();
        fonts
    }

    fn apply(&self) {
        let font = self.current.borrow();
        let family = font
            .family
            .as_deref()
            .map(|family| {
                let escaped = family
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace(['\r', '\n', '\0'], "");
                format!("font-family: \"{escaped}\";")
            })
            .unwrap_or_default();
        self.provider.load_from_data(&format!(
            "textview.document-read, textview.document-live {{ {family} font-size: {}px; }}",
            font.size,
        ));
    }

    fn persist(&self) -> Result<(), String> {
        let file = glib::KeyFile::new();
        let font = self.current.borrow();
        file.set_string(
            "Reading",
            "FontFamily",
            font.family.as_deref().unwrap_or(""),
        );
        file.set_double("Reading", "FontSize", font.size);
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        gio::File::for_path(&self.path)
            .replace_contents(
                file.to_data().as_bytes(),
                None,
                false,
                gio::FileCreateFlags::PRIVATE,
                gio::Cancellable::NONE,
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(super) fn present(self: &Rc<Self>, root: &gtk::Overlay, notify: impl Fn(&str) + 'static) {
        let current = self.current.borrow().clone();
        let family_dialog = gtk::FontDialog::builder()
            .title("Choose a reading font")
            .build();
        let family = gtk::FontDialogButton::new(Some(family_dialog));
        family.set_level(gtk::FontLevel::Family);
        family.set_use_size(false);
        let mut description = pango::FontDescription::new();
        if let Some(name) = current.family.as_deref() {
            description.set_family(name);
            family.set_font_desc(&description);
        }
        let size = gtk::SpinButton::with_range(12.0, 38.0, 1.0);
        size.set_value(current.size);
        let reset = gtk::Button::with_label("Use system font");
        reset.add_css_class("pill");
        reset.set_halign(gtk::Align::Start);
        reset.set_margin_top(10);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 8);
        layout.add_css_class("appearance-content");
        let fields: [(&str, &gtk::Widget); 2] = [
            ("Reading font", family.as_ref()),
            ("Text size", size.as_ref()),
        ];
        for (label, field) in fields {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.add_css_class("appearance-row");
            row.append(
                &gtk::Label::builder()
                    .label(label)
                    .hexpand(true)
                    .xalign(0.0)
                    .build(),
            );
            row.append(field);
            layout.append(&row);
        }
        layout.append(&reset);
        let draft = self.clone();
        family.connect_font_desc_notify(move |button| {
            let name = button
                .font_desc()
                .and_then(|desc| desc.family())
                .map(|name| name.to_string());
            draft.current.borrow_mut().family = name;
            draft.apply();
        });
        let draft = self.clone();
        size.connect_value_changed(move |row| {
            draft.current.borrow_mut().size = row.value();
            draft.apply();
        });
        let draft = self.clone();
        reset.connect_clicked(move |_| {
            family.set_font_desc(&pango::FontDescription::new());
            draft.current.borrow_mut().family = None;
            draft.apply();
        });
        let saved = self.clone();
        crate::chrome::dialog(
            root,
            "Reading appearance",
            &layout,
            crate::chrome::DialogSize::Centered(495),
            move || {
                if let Err(error) = saved.persist() {
                    notify(&format!("Could not save reading appearance. {error}"));
                }
            },
        );
    }
}
