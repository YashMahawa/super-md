use gtk::prelude::*;
use crate::i18n::{n_, tr};
use gtk::{gio, glib};
use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::rc::{Rc, Weak};

pub(super) const DEFAULT_SIZE: f64 = 18.0;
pub(super) const DEFAULT_LEADING: f64 = 1.65;
const DEFAULT_FAMILY: &str = "Manrope";

/// The bundled Manrope file: beside the executable when installed, else the
/// source tree's copy.
pub(crate) fn bundled_manrope() -> PathBuf {
    crate::app_dirs::installed("Manrope.ttf")
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../smd-core/fonts/Manrope.ttf"))
}

/// Imported library fonts, for renderers outside Pango (SVG diagrams).
pub(crate) fn library_paths() -> Vec<PathBuf> {
    library_files()
}

pub(super) fn register_bundled() {
    let font = bundled_manrope();
    if font.is_file() {
        if let Some(map) = gtk::Label::new(None).pango_context().font_map() {
            if let Err(error) = add_font_file(&map, &font) {
                eprintln!("Could not register the bundled Manrope font: {error}");
            }
        }
    }
    register_library();
}

/// Make a font file available to `map`. Pango 1.56 has
/// pango_font_map_add_font_file; older Pango (Ubuntu 24.04 has 1.52) gets
/// the same result from fontconfig, as Pango 1.56 does internally: add the
/// file to the font map's FcConfig and tell the map its config changed.
/// Both are looked up at run time, so one binary uses whichever exists.
fn add_font_file(map: &pango::FontMap, path: &std::path::Path) -> Result<(), String> {
    use glib::translate::ToGlibPtr;
    use std::os::raw::{c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;
    let file = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
    let map_ptr: *mut pango::ffi::PangoFontMap = map.to_glib_none().0;
    let symbol = |name: &std::ffi::CStr| unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    let native = symbol(c"pango_font_map_add_font_file");
    if !native.is_null() {
        let add: unsafe extern "C" fn(*mut pango::ffi::PangoFontMap, *const c_char, *mut *mut glib::ffi::GError) -> c_int =
            unsafe { std::mem::transmute(native) };
        let mut error = std::ptr::null_mut();
        if unsafe { add(map_ptr, file.as_ptr(), &mut error) } != 0 {
            return Ok(());
        }
        let message = if error.is_null() {
            "the font could not be added".to_owned()
        } else {
            let error: glib::Error = unsafe { glib::translate::from_glib_full(error) };
            error.message().to_owned()
        };
        return Err(message);
    }
    let is_fc = glib::Type::from_name("PangoFcFontMap").is_some_and(|fc| map.type_().is_a(fc));
    let (get_config, add_app_font, changed) = (
        symbol(c"pango_fc_font_map_get_config"),
        symbol(c"FcConfigAppFontAddFile"),
        symbol(c"pango_fc_font_map_config_changed"),
    );
    if !is_fc || get_config.is_null() || add_app_font.is_null() || changed.is_null() {
        return Err("this Pango cannot add font files".to_owned());
    }
    unsafe {
        let get_config: unsafe extern "C" fn(*mut c_void) -> *mut c_void = std::mem::transmute(get_config);
        let add_app_font: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int = std::mem::transmute(add_app_font);
        let changed: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(changed);
        // A null FcConfig is fontconfig's current one, which the map then uses.
        let config = get_config(map_ptr.cast());
        if add_app_font(config, file.as_ptr()) == 0 {
            return Err("fontconfig could not read the font".to_owned());
        }
        changed(map_ptr.cast());
    }
    Ok(())
}

/// The private font library Qt's "Import font…" fills; the GTK edition
/// shares it, so a font imported in either edition is available in both.
fn library() -> PathBuf {
    glib::user_data_dir().join("SuperMD/super-md/qt-studio/fonts")
}

const LIBRARY_FILES: usize = 32;
const LIBRARY_BYTES: u64 = 64_000_000;
const FONT_BYTES: u64 = 20_000_000;

/// Library file names: a SHA-256 hex digest with a .ttf or .otf suffix.
fn library_name(name: &str) -> bool {
    let Some((digest, suffix)) = name.rsplit_once('.') else { return false };
    digest.len() == 64
        && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(suffix, "ttf" | "otf")
}

fn library_files() -> Vec<PathBuf> {
    let directory = library();
    std::fs::read(directory.join("index.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|name| library_name(name))
        .take(LIBRARY_FILES)
        .map(|name| directory.join(name))
        .filter(|path| path.metadata().is_ok_and(|meta| meta.len() > 0 && meta.len() <= FONT_BYTES))
        .collect()
}

fn register_library() {
    let Some(map) = gtk::Label::new(None).pango_context().font_map() else { return };
    for path in library_files() {
        let _ = add_font_file(&map, &path);
    }
}

fn families() -> std::collections::BTreeSet<String> {
    gtk::Label::new(None)
        .pango_context()
        .list_families()
        .iter()
        .map(|family| family.name().to_string())
        .collect()
}

/// Copy a TrueType or OpenType file into the private library (Qt's limits:
/// 20 MB a font, 32 files or 64 MB in all) and return its family name.
fn import_font(source: &std::path::Path) -> Result<String, String> {
    let suffix = source
        .extension()
        .and_then(|suffix| suffix.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|suffix| suffix == "ttf" || suffix == "otf");
    let size = source.metadata().map(|meta| meta.len()).unwrap_or(0);
    let (Some(suffix), true) = (suffix, size > 0 && size <= FONT_BYTES) else {
        return Err(tr("Choose a TrueType or OpenType font under 20 MB.").into());
    };
    let data = std::fs::read(source).map_err(|error| error.to_string())?;
    let digest = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &data)
        .ok_or(tr("This file could not be read as a font."))?;
    let directory = library();
    let target = directory.join(format!("{digest}.{suffix}"));
    let mut records = library_files();
    if !records.contains(&target) {
        let total: u64 = records.iter().filter_map(|path| path.metadata().ok()).map(|meta| meta.len()).sum();
        if records.len() >= LIBRARY_FILES || total + data.len() as u64 > LIBRARY_BYTES {
            return Err(tr("The font library limit is 32 files or 64 MB.").into());
        }
    }
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let partial = directory.join(format!(".{digest}.{suffix}.part"));
    std::fs::write(&partial, &data)
        .and_then(|()| std::fs::rename(&partial, &target))
        .map_err(|error| error.to_string())?;
    let before = families();
    let map = gtk::Label::new(None).pango_context().font_map().ok_or(tr("Fonts are unavailable."))?;
    if add_font_file(&map, &target).is_err() {
        let _ = std::fs::remove_file(&target);
        return Err(tr("This file could not be read as a font.").into());
    }
    // A new family shows up in the font map; a font already registered (an
    // earlier import) is named by fontconfig instead.
    let family = families()
        .difference(&before)
        .next()
        .cloned()
        .or_else(|| {
            std::process::Command::new("fc-scan")
                .args(["--format", "%{family[0]}"])
                .arg(&target)
                .output()
                .ok()
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
        })
        .ok_or(tr("This file could not be read as a font."))?;
    if !records.contains(&target) {
        records.push(target);
    }
    let mut names: Vec<String> = records
        .iter()
        .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names.dedup();
    let index = directory.join("index.json");
    let partial = directory.join(".index.json.part");
    std::fs::write(&partial, serde_json::to_vec(&names).unwrap_or_default())
        .and_then(|()| std::fs::rename(&partial, &index))
        .map_err(|error| error.to_string())?;
    Ok(family)
}

thread_local! {
    static PREFERENCES: OnceCell<Rc<ReadingFont>> = const { OnceCell::new() };
}

#[derive(Clone)]
struct Font {
    family: Option<String>,
    /// The reading size in pixels: `percent` of the screen's base.
    size: f64,
    /// Text size as the user sets it, in percent of `screen_base`.
    percent: f64,
    width: f64,
    line_height: f64,
    touchpad: f64,
    center_lock: bool,
    latex_autofix: bool,
}

/// Source mode's monospace size relative to the reading size (Qt's editor).
pub(super) const SOURCE_SCALE: f64 = 0.8;

const MIN_PERCENT: f64 = 50.0;
const MAX_PERCENT: f64 = 200.0;

/// The reading size at 100 % on a screen 900 logical pixels high: the
/// owner's look (32 px on a 1080p laptop at 100 % scale) is 100 %.
const BASE_AT_900: f64 = 80.0 / 3.0;

/// The reading size at 100 %: `BASE_AT_900`, larger on a taller screen (a
/// 1440p or 4K monitor at its scale), within 0.85–2×. The rest of the UI follows the system
/// scale; only the reading text adapts (as Windows' `Reading::sized`).
pub(super) fn screen_base(display: &gtk::gdk::Display) -> f64 {
    let monitors = display.monitors();
    // The monitor the app's window is on, else the first.
    let shown = gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|window| window.downcast::<gtk::Window>().ok())
        .filter(|window| window.is_visible())
        .max_by_key(|window| window.is_active())
        .and_then(|window| window.surface().and_then(|surface| display.monitor_at_surface(&surface)));
    let height = shown
        .or_else(|| monitors.item(0).and_downcast::<gtk::gdk::Monitor>())
        .map_or(900, |monitor| monitor.geometry().height());
    BASE_AT_900 * screen_factor(height)
}

fn screen_factor(logical_height: i32) -> f64 {
    (f64::from(logical_height) / 900.0).clamp(0.85, 2.0)
}

pub(super) fn settings_path() -> PathBuf {
    crate::app_dirs::config().join("native-gtk.ini")
}

// Editing and scrolling read these flags on every event. Keep the parsed
// file until a local write or an external file change invalidates it.
struct Settings {
    path: PathBuf,
    file: RefCell<Option<glib::KeyFile>>,
    dirty: Arc<AtomicBool>,
    _monitor: Option<gio::FileMonitor>,
}

impl Settings {
    fn new(path: PathBuf) -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        let monitor = gio::File::for_path(&path)
            .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE).ok();
        if let Some(monitor) = &monitor {
            // GIO dispatches on its main context. A notification may arrive
            // while the caller is reading, or on a different test thread.
            let changed = dirty.clone();
            monitor.connect_changed(move |_, _, _, _| changed.store(true, Ordering::Release));
        }
        Self { path, dirty, file: RefCell::new(None), _monitor: monitor }
    }

    fn read(&self) -> glib::KeyFile {
        if self.dirty.swap(false, Ordering::AcqRel) {
            self.file.take();
        }
        self.file.borrow_mut().get_or_insert_with(|| {
            let file = glib::KeyFile::new();
            let _ = file.load_from_file(&self.path, glib::KeyFileFlags::NONE);
            file
        }).clone()
    }
}

thread_local! {
    static SETTINGS: Settings = Settings::new(settings_path());
}

pub(super) fn settings() -> glib::KeyFile {
    SETTINGS.with(Settings::read)
}

#[gtk::test]
fn cached_settings_reload_after_invalidation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.ini");
    std::fs::write(&path, "[Writing]\nAutosave=false\n").unwrap();
    let settings = Settings::new(path.clone());
    assert!(!settings.read().boolean("Writing", "Autosave").unwrap());
    std::fs::write(path, "[Writing]\nAutosave=true\n").unwrap();
    assert!(!settings.read().boolean("Writing", "Autosave").unwrap());
    settings.dirty.store(true, Ordering::Release);
    assert!(settings.read().boolean("Writing", "Autosave").unwrap());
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
    if file.save_to_file(&path).is_ok() {
        SETTINGS.with(|settings| settings.file.replace(Some(file)));
    }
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
            size: 0.0,
            percent: file
                .double("Reading", "TextPercent")
                .ok()
                .filter(|value| (MIN_PERCENT..=MAX_PERCENT).contains(value))
                // Once: an older build's size in pixels becomes the
                // percent that gives it on this screen, so nothing jumps.
                .unwrap_or_else(|| {
                    let pixels = number("FontSize", 6.0..=38.0, screen_base(display));
                    (pixels / screen_base(display) * 100.0).round().clamp(MIN_PERCENT, MAX_PERCENT)
                }),
            width: number("WidthPercent", 50.0..=150.0, 90.0),
            line_height: number("LineHeight", 1.15..=2.2, DEFAULT_LEADING),
            touchpad: crate::momentum::snap_percent(number("TouchpadScrollSpeed", crate::momentum::MIN_PERCENT..=crate::momentum::MAX_PERCENT, 125.0)),
            center_lock: file.boolean("Reading", "CenterLock").unwrap_or(true),
            latex_autofix: file.boolean("Reading", "LatexAutofix").unwrap_or(true),
        };
        let migrated = file.double("Reading", "TextPercent").is_err();
        let mut current = current;
        current.size = screen_base(display) * current.percent / 100.0;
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
        // (Tests never write the real settings file.)
        if migrated && !cfg!(test) {
            let _ = fonts.persist();
        }
        // A monitor added, removed or rescaled moves the base.
        let monitors = display.monitors();
        let weak = Rc::downgrade(&fonts);
        let watch = move |monitor: &gtk::gdk::Monitor| {
            let weak = weak.clone();
            monitor.connect_geometry_notify(move |monitor| {
                if let (Some(fonts), Some(display)) = (weak.upgrade(), Some(monitor.display())) {
                    fonts.rebase(&display);
                }
            });
        };
        for monitor in (0..monitors.n_items()).filter_map(|index| monitors.item(index).and_downcast::<gtk::gdk::Monitor>()) {
            watch(&monitor);
        }
        let weak = Rc::downgrade(&fonts);
        let target = display.downgrade();
        monitors.connect_items_changed(move |monitors, position, _, added| {
            for index in position..position + added {
                if let Some(monitor) = monitors.item(index).and_downcast::<gtk::gdk::Monitor>() {
                    watch(&monitor);
                }
            }
            if let (Some(fonts), Some(display)) = (weak.upgrade(), target.upgrade()) {
                fonts.rebase(&display);
            }
        });
        fonts
    }

    /// Recompute the pixel size for the screen as it is now.
    pub(super) fn rebase(&self, display: &gtk::gdk::Display) {
        let size = {
            let font = self.current.borrow();
            screen_base(display) * font.percent / 100.0
        };
        if (size - self.current.borrow().size).abs() > 0.01 {
            self.current.borrow_mut().size = size;
            self.apply(true);
        }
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

    /// The reading size in pixels, with the desktop's text scaling applied.
    pub(super) fn size(&self) -> f64 {
        self.current.borrow().size * crate::settings::system_text_scale()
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
            "textview.document-read, textview.document-live, .table-cell, textview.code-scroll-text {{ {family} font-size: {}px; }}\
             textview.document-source.source-code {{ font-family: \"JetBrains Mono\", \"JetBrainsMono Nerd Font Mono\", \"Noto Sans Mono\", monospace; font-size: {:.1}px; }}",
            font.size * crate::settings::system_text_scale(),
            font.size * crate::settings::system_text_scale() * SOURCE_SCALE,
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
        file.set_double("Reading", "TextPercent", font.percent);
        // Older builds still read pixels.
        file.set_double("Reading", "FontSize", font.size.round());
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
        let reset = gtk::Button::with_label(tr("Use default font"));
        reset.add_css_class("settings-text-button");
        let reading = crate::settings::section();
        reading.append(&crate::settings::heading(tr("Reading")));
        let layout = crate::settings::card();
        let font_row = gtk::Box::new(gtk::Orientation::Vertical, 10);
        font_row.add_css_class("appearance-row");
        font_row.append(
            &gtk::Label::builder()
                .label(tr("Reading font"))
                .hexpand(true)
                .xalign(0.0)
                .build(),
        );
        font_row.append(family.widget());
        let font_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        family.widget().update_property(&[gtk::accessible::Property::Description(tr("Reading font"))]);
        let import = crate::settings::glyph_button("smd-add-symbolic", tr("Import font…"));
        font_actions.append(&import);
        font_actions.append(&reset);
        font_row.append(&font_actions);
        font_row.append(&crate::settings::note(tr(
            "TTF and OTF fonts stay private to the app and also appear in PDF export and sharing.",
        )));
        layout.append(&font_row);
        self.setting_slider(&layout, n_("Text size"), (MIN_PERCENT, MAX_PERCENT, 5.0), current.percent, |font, value| {
            font.percent = value;
            font.size = gtk::gdk::Display::default().map_or(DEFAULT_SIZE, |display| screen_base(&display)) * value / 100.0;
        }, true);
        self.setting_slider(&layout, n_("Reading width"), (50.0, 150.0, 1.0), current.width, |font, value| font.width = value, false);
        // The width's note sits in its own row, as the font's does.
        let width_note = crate::settings::note(tr("Adapts to this window and fullscreen, without a fixed pixel limit."));
        match layout.last_child().and_downcast::<gtk::Box>() {
            Some(row) => row.append(&width_note),
            None => layout.append(&width_note),
        }
        self.setting_slider(
            &layout,
            n_("Vertical spacing"),
            (1.15, 2.2, 0.05),
            current.line_height,
            |font, value| font.line_height = value,
            false,
        );
        self.setting_slider(
            &layout,
            n_("Touchpad scroll speed"),
            (crate::momentum::MIN_PERCENT, crate::momentum::MAX_PERCENT, 5.0),
            current.touchpad,
            |font, value| font.touchpad = crate::momentum::snap_percent(value),
            false,
        );
        reading.append(&layout);
        reading.append(&crate::zoom::controls());
        let draft = self.clone();
        family.connect_chosen(move |name| {
            draft.current.borrow_mut().family = Some(name.to_owned());
            draft.apply(false);
        });
        let draft = self.clone();
        let shown = family.clone();
        reset.connect_clicked(move |_| {
            shown.show(DEFAULT_FAMILY);
            draft.current.borrow_mut().family = None;
            draft.apply(false);
        });
        let draft = self.clone();
        let chooser = family.clone();
        let parent = root.clone();
        let told = notify.clone();
        import.connect_clicked(move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(tr("Fonts (TTF, OTF)")));
            filter.add_suffix("ttf");
            filter.add_suffix("otf");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let dialog = gtk::FileDialog::builder()
                .title(tr("Import font"))
                .modal(true)
                .filters(&filters)
                .default_filter(&filter)
                .build();
            let window = parent.root().and_downcast::<gtk::Window>();
            let (draft, chooser, told) = (draft.clone(), chooser.clone(), told.clone());
            dialog.open(window.as_ref(), gio::Cancellable::NONE, move |result| {
                let Some(path) = result.ok().and_then(|file| file.path()) else { return };
                match import_font(&path) {
                    Ok(name) => {
                        chooser.show(&name);
                        draft.current.borrow_mut().family = Some(name.clone());
                        draft.apply(false);
                        told(&trf!("Imported {name} for reading and PDF export", name = name));
                    }
                    Err(error) => told(&error),
                }
            });
        });
        let writing = crate::settings::section();
        // Every page opens with its heading, as Reading does.
        writing.append(&crate::settings::heading(tr("Writing")));
        writing.append(&crate::session::writing_controls(root));
        writing.append(&crate::settings::heading(tr("Writing assistance")));
        let assistance = crate::settings::card();
        let owner = self.clone();
        assistance.append(&crate::settings::switch_row(
            tr("LaTeX autofix on paste"),
            Some(tr("Repairs validated LaTeX and escaped Markdown in pasted text (ChatGPT-style \\( \\) and \\[ \\] delimiters) in Source, Split and Live. Code, links and currency are protected; Undo restores the paste.")),
            current.latex_autofix,
            move |on| owner.set_latex_autofix(on),
        ));
        let (spell, grammar) = crate::spell::settings();
        for (title, description, key, active) in [
            (n_("Spell check"), n_("Offline spelling with the dictionaries chosen under Language. A note’s lang property (for example lang: de) overrides them."), "SpellCheck", spell),
            (n_("Grammar check"), n_("Repeated words and a/an checks in English."), "GrammarCheck", grammar),
        ] {
            assistance.append(&crate::settings::switch_row(tr(title), Some(tr(description)), active, move |on| {
                update_settings(|file| file.set_boolean("Writing", key, on));
                crate::spell::settings_changed();
            }));
        }
        for (title, description, key, active) in [
            (n_("Auto-pair brackets and quotes"), n_("Typing an opening bracket, quote, backtick or $ adds its partner; typing it over a selection wraps the selection."), "AutoPair", crate::editing::auto_pair()),
            (n_("YouTube links as cards"), n_("A pasted YouTube link becomes a thumbnail card that opens the video. Thumbnails are fetched from YouTube when shown and cached on this computer."), "YouTubeCards", crate::editing::youtube_cards()),
            (n_("Load web previews (YouTube thumbnails)"), n_("YouTube cards download their thumbnails from YouTube when shown. Off, they show a placeholder and nothing is fetched."), "LoadWebPreviews", crate::editing::web_previews()),
            (n_("Sync scrolling in Split"), n_("The rendered side follows the source as you scroll either one."), "SplitScrollSync", crate::editing::split_scroll_sync()),
        ] {
            assistance.append(&crate::settings::switch_row(tr(title), Some(tr(description)), active, move |on| {
                crate::editing::set_flag(key, on);
            }));
        }
        writing.append(&assistance);
        writing.append(&crate::settings::note(tr(
            "Review LaTeX repairs (the bug button in the toolbar) lists every suggested fix in the open note before anything changes.",
        )));
        let appearance = crate::settings::section();
        appearance.append(&crate::appearance::Skin::controls(root, notify.clone()));
        let saved = self.clone();
        crate::settings::present(
            root,
            vec![
                ("appearance", n_("Appearance"), appearance.upcast()),
                ("reading", n_("Reading"), reading.upcast()),
                ("writing", n_("Writing"), writing.upcast()),
                ("language", n_("Language"), crate::settings::language_page()),
                ("accessibility", n_("Accessibility"), crate::settings::accessibility_page(notify.clone())),
                ("python", n_("Python"), crate::python_cell::settings_page()),
                ("updates", n_("Updates"), crate::app_pages::updates_page()),
                ("storage", n_("Storage"), crate::app_pages::storage_page()),
                ("agents", n_("AI agents"), crate::agent_setup::settings_page(notify.clone())),
            ],
            crate::settings::take_next_page().unwrap_or("appearance"),
            move || {
                if let Err(error) = saved.persist() {
                    notify(&trf!("Could not save reading appearance. {error}", error = error));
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
        let row = gtk::Box::new(gtk::Orientation::Vertical, 16);
        row.add_css_class("appearance-row");
        let caption = gtk::Label::builder().xalign(0.0).build();
        row.append(&caption);
        let scale = crate::slider::Slider::with_range(range.0, range.1, range.2);
        scale.update_property(&[gtk::accessible::Property::Label(tr(label))]);
        scale.set_value(initial);
        let suffix = match label {
            "Text size" | "Reading width" | "Touchpad scroll speed" => "%",
            _ => "",
        };
        let digits = if range.2 < 1.0 { 2 } else { 0 };
        let name = tr(label).to_owned();
        let show = move |value: f64| format!("{name}: {value:.digits$}{suffix}");
        caption.set_text(&show(initial));
        let target = caption.downgrade();
        let snapping = label == "Touchpad scroll speed";
        scale.connect_value_changed(move |scale| {
            // Scroll speed moves in 5% steps up to 150%, 25% above.
            let value = if snapping { crate::momentum::snap_percent(scale.value()) } else { scale.value() };
            if let Some(caption) = target.upgrade() {
                caption.set_text(&show(value));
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

#[cfg(test)]
mod size_tests {
    use super::{screen_factor, BASE_AT_900};

    #[test]
    fn text_size_follows_the_screen_and_keeps_the_owners_look() {
        // A laptop keeps the base; a 1080p screen is 1.2×; a 4K monitor at
        // 100 % stops at 2×; a small screen at 0.85×.
        assert_eq!(screen_factor(900), 1.0);
        assert!((screen_factor(1080) - 1.2).abs() < 1e-9);
        assert_eq!(screen_factor(2160), 2.0);
        assert_eq!(screen_factor(600), 0.85);
        // The owner's 32 px on their 1080p laptop migrates to 100 %.
        let percent = (32.0 / (BASE_AT_900 * screen_factor(1080)) * 100.0).round();
        assert_eq!(percent, 100.0);
    }
}
