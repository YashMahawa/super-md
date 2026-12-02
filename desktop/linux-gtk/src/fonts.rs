use gtk::prelude::*;
use gtk::{gio, glib};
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
    center_lock: bool,
    latex_autofix: bool,
}

/// Source mode's monospace size relative to the reading size (Qt's editor).
pub(super) const SOURCE_SCALE: f64 = 0.8;

pub(super) fn settings_path() -> PathBuf {
    glib::user_config_dir().join("super-md/native-gtk.ini")
}

/// Change a few keys in the GTK settings file, keeping everything else.
pub(super) fn update_settings(change: impl FnOnce(&glib::KeyFile)) {
    let path = settings_path();
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(&path, glib::KeyFileFlags::KEEP_COMMENTS);
    change(&file);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = file.save_to_file(&path);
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
        let path = settings_path();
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
            center_lock: file.boolean("Reading", "CenterLock").unwrap_or(true),
            latex_autofix: file.boolean("Reading", "LatexAutofix").unwrap_or(true),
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

    /// Repair ChatGPT-style LaTeX and Markdown when pasting (Qt's
    /// "latexAutofix").
    pub(super) fn latex_autofix(&self) -> bool {
        self.current.borrow().latex_autofix
    }

    pub(super) fn set_latex_autofix(&self, on: bool) {
        self.current.borrow_mut().latex_autofix = on;
        let _ = self.persist();
    }

    pub(super) fn center_lock(&self) -> bool {
        self.current.borrow().center_lock
    }

    pub(super) fn set_center_lock(&self, locked: bool) {
        self.current.borrow_mut().center_lock = locked;
        let _ = self.persist();
    }

    pub(super) fn family(&self) -> Option<String> {
        self.current.borrow().family.clone()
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
            "textview.document-read, textview.document-live, .table-cell {{ {family} font-size: {}px; }}\
             textview.document-source.source-code {{ font-family: \"JetBrains Mono\", \"JetBrainsMono Nerd Font Mono\", \"Noto Sans Mono\", monospace; font-size: {:.1}px; }}",
            font.size,
            font.size * SOURCE_SCALE,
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
        // Keep keys other parts own (zoom, the one-time Qt import marker).
        let _ = file.load_from_file(&self.path, glib::KeyFileFlags::KEEP_COMMENTS);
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
        file.set_boolean("Reading", "CenterLock", font.center_lock);
        file.set_boolean("Reading", "LatexAutofix", font.latex_autofix);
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
        let family = crate::choice::FontField::new(current.family.as_deref().unwrap_or(DEFAULT_FAMILY));
        let reset = gtk::Button::with_label("Use default font");
        reset.add_css_class("pill");
        reset.set_halign(gtk::Align::Start);
        let reading = crate::settings::section();
        reading.append(&crate::settings::heading("Reading"));
        reading.append(&crate::settings::note(
            "Read and Live use these. Width adapts to this window and fullscreen, without a fixed pixel limit.",
        ));
        let layout = crate::settings::card();
        let font_row = gtk::Box::new(gtk::Orientation::Vertical, 10);
        font_row.add_css_class("appearance-row");
        font_row.append(
            &gtk::Label::builder()
                .label("Reading font")
                .hexpand(true)
                .xalign(0.0)
                .build(),
        );
        font_row.append(family.widget());
        layout.append(&font_row);
        self.setting_slider(&layout, "Text size", (6.0, 38.0, 1.0), current.size, |font, value| font.size = value, true);
        self.setting_slider(&layout, "Reading width", (50.0, 150.0, 1.0), current.width, |font, value| font.width = value, false);
        self.setting_slider(
            &layout,
            "Vertical spacing",
            (1.15, 2.2, 0.05),
            current.line_height,
            |font, value| font.line_height = value,
            false,
        );
        self.setting_slider(
            &layout,
            "Touchpad scroll speed",
            (50.0, 200.0, 5.0),
            current.touchpad,
            |font, value| font.touchpad = value,
            false,
        );
        reading.append(&layout);
        reading.append(&reset);
        let draft = self.clone();
        family.connect_chosen(move |name| {
            draft.current.borrow_mut().family = Some(name.to_owned());
            draft.apply(false);
        });
        let draft = self.clone();
        reset.connect_clicked(move |_| {
            family.show(DEFAULT_FAMILY);
            draft.current.borrow_mut().family = None;
            draft.apply(false);
        });
        let writing = crate::settings::section();
        writing.append(&crate::settings::heading("Writing assistance"));
        let assistance = crate::settings::card();
        let owner = self.clone();
        assistance.append(&crate::settings::switch_row(
            "LaTeX autofix on paste",
            Some("Repairs validated LaTeX and escaped Markdown in pasted text (ChatGPT-style \\( \\) and \\[ \\] delimiters) in Source, Split and Live. Code, links and currency are protected; Undo restores the paste."),
            current.latex_autofix,
            move |on| owner.set_latex_autofix(on),
        ));
        let (spell, grammar) = crate::spell::settings();
        for (title, description, key, active) in [
            ("Spell check", "Offline spelling in English, French and Spanish. Set the note’s lang property to en, fr or es to override the system language.", "SpellCheck", spell),
            ("Grammar check", "Repeated words and a/an checks in English.", "GrammarCheck", grammar),
        ] {
            assistance.append(&crate::settings::switch_row(title, Some(description), active, move |on| {
                update_settings(|file| file.set_boolean("Writing", key, on));
                crate::spell::settings_changed();
            }));
        }
        writing.append(&assistance);
        writing.append(&crate::settings::note(
            "Review LaTeX repairs (the bug button in the toolbar) lists every suggested fix in the open note before anything changes.",
        ));
        let appearance = crate::settings::section();
        appearance.append(&crate::appearance::Skin::controls(root, notify.clone()));
        let saved = self.clone();
        crate::settings::present(
            root,
            vec![
                ("appearance", "Appearance", appearance.upcast()),
                ("reading", "Reading", reading.upcast()),
                ("writing", "Writing", writing.upcast()),
                ("agents", "AI agents", crate::agent_bridge::settings_page(notify.clone())),
            ],
            "appearance",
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
        let caption = gtk::Label::builder().xalign(0.0).build();
        row.append(&caption);
        let scale = crate::slider::Slider::with_range(range.0, range.1, range.2);
        scale.update_property(&[gtk::accessible::Property::Label(label)]);
        scale.set_value(initial);
        let suffix = match label {
            "Text size" => " px",
            "Reading width" | "Touchpad scroll speed" => "%",
            _ => "",
        };
        let digits = if range.2 < 1.0 { 2 } else { 0 };
        let name = label.to_owned();
        let show = move |value: f64| format!("{name}: {value:.digits$}{suffix}");
        caption.set_text(&show(initial));
        let target = caption.downgrade();
        scale.connect_value_changed(move |scale| {
            if let Some(caption) = target.upgrade() {
                caption.set_text(&show(scale.value()));
            }
        });
        scale.set_hexpand(true);
        row.append(&scale);
        layout.append(&row);
        let settings = self.clone();
        scale.connect_value_changed(move |scale| {
            update(&mut settings.current.borrow_mut(), scale.value());
            settings.apply(resize_math);
        });
    }
}
