use gtk::prelude::*;
use gtk::{gio, glib, pango};
use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

pub(super) const DEFAULT_SIZE: f64 = 18.0;
pub(super) const DEFAULT_LEADING: f64 = 1.65;
const DEFAULT_FAMILY: &str = "Manrope";

pub(super) fn register_bundled() {
    let beside_executable = std::env::current_exe()
        .ok()
        .map(|path| path.with_file_name("Manrope.ttf"))
        .filter(|path| path.is_file());
    let font = beside_executable.unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../smd-core/fonts/Manrope.ttf")
    });
    if font.is_file() {
        if let Some(map) = gtk::Label::new(None).pango_context().font_map() {
            if let Err(error) = map.add_font_file(&font) {
                eprintln!("Could not register the bundled Manrope font: {error}");
            }
        }
    }
}

thread_local! {
    static PREFERENCES: OnceCell<Rc<ReadingFont>> = const { OnceCell::new() };
}

#[derive(Clone)]
struct Font {
    family: Option<String>,
    size: f64,
    width: f64,
    line_height: f64,
    touchpad: f64,
}

pub(super) struct ReadingFont {
    current: RefCell<Font>,
    provider: gtk::CssProvider,
    path: PathBuf,
    observers: RefCell<Vec<Weak<crate::DocumentWindow>>>,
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
        let number = |key, allowed: std::ops::RangeInclusive<f64>, default| {
            file.double("Reading", key)
                .ok()
                .filter(|value| allowed.contains(value))
                .unwrap_or(default)
        };
        let current = Font {
            family: file
                .string("Reading", "FontFamily")
                .ok()
                .filter(|family| !family.is_empty())
                .map(|family| family.to_string()),
            size: number("FontSize", 6.0..=38.0, DEFAULT_SIZE),
            width: number("WidthPercent", 50.0..=150.0, 90.0),
            line_height: number("LineHeight", 1.15..=2.2, DEFAULT_LEADING),
            touchpad: number("TouchpadScrollSpeed", 50.0..=200.0, 125.0),
        };
        let fonts = Rc::new(Self {
            current: RefCell::new(current),
            provider: gtk::CssProvider::new(),
            path,
            observers: RefCell::new(Vec::new()),
        });
        gtk::style_context_add_provider_for_display(
            display,
            &fonts.provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        fonts.apply(false);
        fonts
    }

    pub(super) fn size(&self) -> f64 {
        self.current.borrow().size
    }
    pub(super) fn width(&self) -> f64 {
        self.current.borrow().width
    }
    pub(super) fn line_height(&self) -> f64 {
        self.current.borrow().line_height
    }
    pub(super) fn touchpad_speed(&self) -> f64 {
        self.current.borrow().touchpad / 100.0
    }

    pub(super) fn watch(&self, document: &Rc<crate::DocumentWindow>) {
        self.observers.borrow_mut().push(Rc::downgrade(document));
    }

    pub(super) fn appearance_changed(&self) {
        self.apply(true);
    }

    fn apply(&self, resize_math: bool) {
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
            .unwrap_or_else(|| {
                format!("font-family: \"{DEFAULT_FAMILY}\", \"Noto Sans\", sans-serif;")
            });
        self.provider.load_from_data(&format!(
            "textview.document-read, textview.document-live, .table-cell {{ {family} font-size: {}px; }}",
            font.size,
        ));
        drop(font);
        self.observers.borrow_mut().retain(|watcher| {
            if let Some(document) = watcher.upgrade() {
                document.update_reading_appearance(self, resize_math);
                true
            } else {
                false
            }
        });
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
        file.set_double("Reading", "WidthPercent", font.width);
        file.set_double("Reading", "LineHeight", font.line_height);
        file.set_double("Reading", "TouchpadScrollSpeed", font.touchpad);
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
        let notify: Rc<dyn Fn(&str)> = Rc::new(notify);
        let current = self.current.borrow().clone();
        let family_dialog = gtk::FontDialog::builder()
            .title("Choose a reading font")
            .build();
        let family = gtk::FontDialogButton::new(Some(family_dialog));
        family.set_level(gtk::FontLevel::Family);
        family.set_use_size(false);
        let mut description = pango::FontDescription::new();
        description.set_family(current.family.as_deref().unwrap_or(DEFAULT_FAMILY));
        family.set_font_desc(&description);
        let reset = gtk::Button::with_label("Use default font");
        reset.add_css_class("pill");
        reset.set_halign(gtk::Align::Start);
        reset.set_margin_top(10);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let font_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        font_row.add_css_class("appearance-row");
        font_row.append(
            &gtk::Label::builder()
                .label("Reading font")
                .hexpand(true)
                .xalign(0.0)
                .build(),
        );
        font_row.append(&family);
        layout.append(&font_row);
        self.setting_slider(
            &layout,
            "Text size",
            (6.0, 38.0, 1.0),
            current.size,
            |font, value| {
                font.size = value;
            },
            true,
        );
        self.setting_slider(
            &layout,
            "Reading width",
            (50.0, 150.0, 1.0),
            current.width,
            |font, value| {
                font.width = value;
            },
            false,
        );
        self.setting_slider(
            &layout,
            "Vertical spacing",
            (1.15, 2.2, 0.05),
            current.line_height,
            |font, value| {
                font.line_height = value;
            },
            false,
        );
        self.setting_slider(
            &layout,
            "Touchpad scroll speed",
            (50.0, 200.0, 5.0),
            current.touchpad,
            |font, value| {
                font.touchpad = value;
            },
            false,
        );
        layout.append(&reset);
        let draft = self.clone();
        family.connect_font_desc_notify(move |button| {
            let name = button
                .font_desc()
                .and_then(|desc| desc.family())
                .map(|name| name.to_string());
            draft.current.borrow_mut().family = name;
            draft.apply(false);
        });
        let draft = self.clone();
        reset.connect_clicked(move |_| {
            family.set_font_desc(&pango::FontDescription::from_string(DEFAULT_FAMILY));
            draft.current.borrow_mut().family = None;
            draft.apply(false);
        });
        let saved = self.clone();
        let pages = gtk::Stack::new();
        pages.set_vhomogeneous(false);
        pages.set_transition_type(gtk::StackTransitionType::Crossfade);
        pages.add_named(
            &crate::appearance::Skin::controls(root, notify.clone()),
            Some("appearance"),
        );
        pages.add_named(&layout, Some("reading"));
        let sections = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        sections.add_css_class("mode-switcher");
        sections.set_halign(gtk::Align::Start);
        let mut group: Option<gtk::ToggleButton> = None;
        for (page, label) in [("appearance", "Appearance"), ("reading", "Reading")] {
            let button = gtk::ToggleButton::with_label(label);
            button.set_group(group.as_ref());
            if group.is_none() {
                group = Some(button.clone());
            }
            button.set_active(page == "reading");
            let stack = pages.clone();
            button.connect_toggled(move |button| {
                if button.is_active() {
                    stack.set_visible_child_name(page);
                }
            });
            sections.append(&button);
        }
        pages.set_visible_child_name("reading");
        let settings = gtk::Box::new(gtk::Orientation::Vertical, 12);
        settings.add_css_class("appearance-content");
        settings.append(&sections);
        settings.append(&pages);
        crate::chrome::dialog(
            root,
            "Settings",
            &settings,
            crate::chrome::DialogSize::Centered(495),
            move || {
                if let Err(error) = saved.persist() {
                    notify(&format!("Could not save reading appearance. {error}"));
                }
            },
        );
    }

    fn setting_slider(
        self: &Rc<Self>,
        layout: &gtk::Box,
        label: &str,
        range: (f64, f64, f64),
        initial: f64,
        update: impl Fn(&mut Font, f64) + 'static,
        resize_math: bool,
    ) {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
        row.add_css_class("appearance-row");
        row.append(&gtk::Label::builder().label(label).xalign(0.0).build());
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, range.0, range.1, range.2);
        scale.add_css_class("expressive-slider");
        scale.set_draw_value(true);
        scale.set_value_pos(gtk::PositionType::Right);
        scale.set_digits(if range.2 < 1.0 { 2 } else { 0 });
        scale.update_property(&[gtk::accessible::Property::Label(label)]);
        scale.set_value(initial);
        row.append(&scale);
        layout.append(&row);
        let settings = self.clone();
        scale.connect_value_changed(move |scale| {
            update(&mut settings.current.borrow_mut(), scale.value());
            settings.apply(resize_math);
        });
    }
}
