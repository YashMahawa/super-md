use crate::python;
use crate::icons::{Icon, Icons};
use crate::{
    accents::{self, Kind, SWATCHES},
    chrome::Canvas,
    session::{Preferences, Reading, Theme},
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{DRAWITEMSTRUCT, EM_LIMITTEXT, ODS_FOCUS},
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetCapture, GetFocus, ReleaseCapture, SetCapture, SetFocus},
        WindowsAndMessaging::*,
    },
};

#[path = "settings_access.rs"]
mod a11y;

const WORKSPACE: i32 = 1600;
const STUDY: i32 = 1604;
const SEED: i32 = 1608;
const NAV: i32 = 1800;
/// Accessibility › Interface text size, a segmented group as GTK.
const TEXT_SIZE: i32 = 1750;
const READING: i32 = 1640;
const WRITING: i32 = 1650;
const MOTION: i32 = 1665;
/// Settings › Writing › New notes folder.
const NOTE_FOLDER: i32 = 1730;
/// Settings › Appearance: theme template and authoring guide, as GTK.
const THEME_EXPORT: i32 = 1740;
const THEME_GUIDE_BUTTON: i32 = 1741;
/// Settings › About › Check for updates: the Windows ZIP updates by hand,
/// like GTK's manual installs, from the releases page (betas included).
const UPDATES: i32 = 1742;
/// Settings › AI agents: opens Reze's agent dialog (local and cloud MCP,
/// Live Agent Access), which the toolbar's agent button also opens.
const AGENTS_OPEN: i32 = 1743;
const THEME_IMPORT: i32 = 1744;
const FONT_IMPORT: i32 = 1745;
const FONT_DEFAULT: i32 = 1746;

/// Ask GitHub off the UI thread; the answer comes back to the Updates page.
unsafe fn check_updates(hwnd: HWND) {
    let button = GetDlgItem(hwnd, UPDATES);
    if windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(button) == 0 {
        return;
    }
    SetWindowTextW(button, wide(crate::i18n::tr("Checking…")).as_ptr());
    windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(button, 0);
    let owner = hwnd as usize;
    std::thread::spawn(move || {
        let answer = crate::update::fetch().and_then(|list| crate::update::newer(&list, env!("CARGO_PKG_VERSION")));
        let message = Box::into_raw(Box::new(answer));
        // Settings may have closed meanwhile; then the answer is dropped.
        if PostMessageW(owner as HWND, UPDATE_EVENT, 0, message as isize) == 0 {
            drop(Box::from_raw(message));
        }
    });
}

unsafe fn choose_font(hwnd: HWND, import: bool) {
    let say = |text: &str| crate::notice::tell(hwnd, text);
    if !import {
        if let Ok(mut chosen) = crate::fonts::CHOSEN.lock() {
            *chosen = Some(None);
        }
        say("Reze uses its default font from the next start.");
        return;
    }
    let Some(path) = crate::platform::file_dialog(hwnd, false, "Fonts (TTF, OTF)\0*.ttf;*.otf\0\0", "ttf") else {
        return;
    };
    let bytes = std::fs::metadata(&path)
        .ok()
        .filter(|meta| meta.len() <= crate::fonts::FONT_LIMIT)
        .and_then(|_| std::fs::read(&path).ok());
    let Some(bytes) = bytes else {
        say("Choose a TrueType or OpenType font under 20 MB.");
        return;
    };
    let Some(family) = crate::fonts::family_of(&bytes) else {
        say("This file could not be read as a font.");
        return;
    };
    let Some(folder) = std::env::var_os("LOCALAPPDATA").map(|base| std::path::PathBuf::from(base).join("Reze").join("fonts")) else {
        return;
    };
    let target = folder.join(path.file_name().unwrap_or_default());
    if std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&target, &bytes)).is_err() {
        say("Fonts are unavailable.");
        return;
    }
    if let Ok(mut chosen) = crate::fonts::CHOSEN.lock() {
        *chosen = Some(Some(target));
    }
    say(&format!("Imported {family}. Read and Live use it from the next start."));
}

/// Import a Reze theme: at most 2 MB, checked by the engine's validator
/// (as GTK does), kept as theme.json in Reze's folder and used until
/// another swatch is chosen.
unsafe fn import_theme(hwnd: HWND, state: &Dialog) {
    let say = |text: &str| crate::notice::tell(hwnd, text);
    let Some(path) = crate::platform::file_dialog(hwnd, false, "Reze theme\0*.json\0\0", "json") else {
        return;
    };
    let text = std::fs::metadata(&path)
        .ok()
        .filter(|meta| meta.len() <= 2 * 1024 * 1024)
        .and_then(|_| std::fs::read_to_string(&path).ok());
    let Some(input) = text.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else {
        say("Choose a theme JSON file under 2 MB.");
        return;
    };
    let Some(engine) = crate::engine_path() else {
        say("The native theme validator is unavailable.");
        return;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let response: Option<serde_json::Value> = crate::formulas::run(&engine, "validate-theme", &input, || false, deadline);
    let Some(response) = response else {
        say("Could not validate the theme.");
        return;
    };
    if !response["theme"].is_object() {
        say(response["error"].as_str().unwrap_or("Could not validate the theme."));
        return;
    }
    let theme = response["theme"].clone();
    if let Some(folder) = std::env::var_os("LOCALAPPDATA").map(|base| std::path::PathBuf::from(base).join("Reze")) {
        let _ = std::fs::create_dir_all(&folder);
        let _ = std::fs::write(folder.join("theme.json"), serde_json::to_string_pretty(&theme).unwrap_or_default());
    }
    crate::accents::set_imported(Some(theme));
    let mut values = state.values.get();
    values.preferences.imported_theme = true;
    state.values.set(values);
    InvalidateRect(hwnd, null(), 0);
    say(&format!("Imported {}. Apply to use it.", crate::accents::imported_name().unwrap_or_default()));
}
const THEME_TEMPLATE: &str = r##"{"format":"supermd-theme","version":1,"name":"My theme","accent":"violet","variants":{"light":{"colors":{},"background":{"pattern":"dots","color":"#7255a5","opacity":0.05,"spacing":24,"angle":0}},"dark":{"colors":{},"background":{"pattern":"dots","color":"#d4bbfc","opacity":0.04,"spacing":24,"angle":0}}},"metrics":{"controlRadius":22,"contentRadius":16,"paragraphSpacing":1.2,"codePadding":18,"headingWeight":700,"headingTracking":-0.02,"textTracking":0,"tableBorderWidth":1}}"##;
const THEME_GUIDE: &str = include_str!("../../../docs/THEMING.md");

unsafe fn export_theme(hwnd: HWND, guide: bool) {
    let (filter, suffix) = if guide {
        ("Markdown\0*.md\0\0", "md")
    } else {
        ("Reze theme\0*.json\0\0", "json")
    };
    let Some(path) = crate::platform::file_dialog(hwnd, true, filter, suffix) else {
        return;
    };
    let text = if guide {
        THEME_GUIDE.to_owned()
    } else {
        // The chosen palette when it is a theme document, else the template.
        let (id, _, _) = crate::accents::SWATCHES[state_accent(hwnd)];
        let theme = crate::accents::document(id)
            .cloned()
            .unwrap_or_else(|| serde_json::from_str(THEME_TEMPLATE).unwrap_or_default());
        serde_json::to_string_pretty(&theme).unwrap_or_default() + "\n"
    };
    let message = match std::fs::write(&path, text) {
        Ok(()) => format!("Exported {}", path.file_name().unwrap_or_default().to_string_lossy()),
        Err(error) => format!("Could not export. {error}"),
    };
    crate::notice::tell(hwnd, &message);
}

unsafe fn state_accent(hwnd: HWND) -> usize {
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog;
    if state.is_null() {
        return 0;
    }
    (*state).values.get().accent.min(crate::accents::SWATCHES.len() - 1)
}

fn note_folder_label() -> String {
    let folder = crate::session::new_note_folder();
    format!(
        "New notes folder: {}…",
        folder.as_deref().and_then(|path| path.file_name()).map_or("Downloads".into(), |name| name.to_string_lossy().into_owned())
    )
}
const SWATCH: i32 = 1670;
/// Settings › Python.
const PY_LIST: i32 = 1700;
const PY_BROWSE: i32 = 1701;
const PY_INSTALL: i32 = 1702;
const PY_REMOVE_OWN: i32 = 1703;
const PY_SPEC: i32 = 1704;
const PY_ADD: i32 = 1705;
const PY_CHIP: i32 = 1706;
const PY_PACKAGES: i32 = 1712;
const PY_UPDATE: i32 = 1713;
const PY_REMOVE: i32 = 1714;
const PY_FIX: i32 = 1715;
const PY_COUNT: i32 = 16;
const PY_PAGE: usize = 5;
/// A worker's news for the Python page (lparam: Box<PyEvent>).
const PY_EVENT: u32 = WM_APP + 40;

enum PyEvent {
    Found(Vec<python::Interpreter>),
    Packages(Vec<(String, String)>),
    Status(String),
    Done(Result<String, String>),
}

#[derive(Default)]
struct PyPage {
    found: Vec<python::Interpreter>,
    packages: Vec<(String, String)>,
    status: String,
    busy: Option<Arc<AtomicBool>>,
    installing: bool,
}
/// A swatch's side and the gap after it, in 96-DPI pixels, as GTK.
const SWATCH_SIDE: i32 = 44;
const SWATCH_STEP: i32 = 54;

const PAGES: [(&str, Icon); 11] = [
    ("Appearance", Icon::Palette),
    ("Reading", Icon::Book),
    ("Writing", Icon::Words),
    ("Language", Icon::Language),
    ("Accessibility", Icon::Accessibility),
    ("Python", Icon::Code),
    ("Updates", Icon::Download),
    ("Storage", Icon::Storage),
    ("AI agents", Icon::Robot),
    ("Keyboard shortcuts", Icon::Keyboard),
    ("About", Icon::Info),
];

const OPTIONS: [(Theme, &str); 4] = [
    (Theme::System, "System"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
    (Theme::Black, "Pure black"),
];

/// Images and Diagrams appearance, GTK's choices in media.rs code order.
const LOOKS: [&str; 5] = ["Original", "Invert in dark themes", "Auto adapt to theme", "Theme monochrome", "Separate from theme"];
const LOOK: i32 = READING + 3;
const TOUCHPAD: i32 = READING + 5;
const SWITCHES: [&str; 13] = [
    "Restore previous tabs",
    "Auto-pair brackets and quotes",
    "YouTube links as cards",
    "Follow the source caret in Split",
    "Break wide equations onto lines",
    "Autosave existing notes",
    "LaTeX autofix on paste",
    "Spell check",
    "Typewriter scrolling",
    "Continue from the last reading position",
    "Grammar check (repeated words, a/an)",
    "Re-fit the page when zoomed out",
    "Load web previews (YouTube thumbnails)",
];
const SHORTCUTS: [(&str, &str); 13] = [
    ("Open note", "Ctrl+O"),
    ("Save note", "Ctrl+S"),
    ("Find in note", "Ctrl+F"),
    ("Find and replace", "Ctrl+H"),
    ("Match whole word", "Alt+W"),
    ("Regular expression", "Alt+R"),
    ("Quick switcher", "Ctrl+P"),
    ("Search across notes", "Ctrl+Shift+F"),
    ("New window", "Ctrl+Shift+N"),
    ("New tab", "Ctrl+N"),
    ("Close tab", "Ctrl+W"),
    ("Reset content zoom", "Ctrl+0"),
    ("Settings", "Ctrl+,"),
];

#[derive(Clone, Copy)]
pub struct Values {
    pub theme: Theme,
    pub fullscreen: Theme,
    pub seed: Option<u32>,
    /// Index into `accents::SWATCHES`.
    pub accent: usize,
    pub reading: Reading,
    pub preferences: Preferences,
}

#[derive(Clone, Copy)]
pub struct Style {
    pub background: u32,
    pub card: u32,
    pub text: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub secondary: u32,
    pub on_secondary: u32,
    pub dark: bool,
    /// The Windows accent (0xRRGGBB) the System swatch shows.
    pub system: Option<u32>,
    pub font: HFONT,
}

/// COLORREF (0x00BBGGRR) to 0xRRGGBB.
fn rgb_of(color: u32) -> u32 {
    (color & 0xff) << 16 | (color & 0xff00) | (color >> 16) & 0xff
}

/// Swatches per row and rows, for the page width (96-DPI pixels).
fn swatch_grid(available: i32) -> (i32, i32) {
    let per_row = (available / SWATCH_STEP).clamp(1, SWATCHES.len() as i32);
    (per_row, (SWATCHES.len() as i32 + per_row - 1) / per_row)
}

/// The Lazy Sunday easter egg: one short meow, unless Windows sounds are off.
unsafe fn meow() {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut scheme = [0u16; 32];
    let mut size = std::mem::size_of_val(&scheme) as u32;
    let read = RegGetValueW(
        HKEY_CURRENT_USER,
        windows_sys::w!("AppEvents\\Schemes"),
        null(),
        RRF_RT_REG_SZ,
        std::ptr::null_mut(),
        scheme.as_mut_ptr().cast(),
        &mut size,
    );
    let silent = read == 0 && String::from_utf16_lossy(&scheme).trim_end_matches('\0') == ".None";
    if !silent {
        PlaySoundW(
            accents::MEOW.as_ptr().cast(),
            std::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

struct Dialog {
    values: Cell<Values>,
    style: Cell<Style>,
    chrome: Canvas,
    background: Cell<HBRUSH>,
    entry: Cell<HBRUSH>,
    /// Title, help, heading and row-title fonts, from the app's font.
    fonts: (HFONT, HFONT, HFONT, HFONT),
    icons: RefCell<Icons>,
    page: Cell<usize>,
    scroll: Cell<i32>,
    extent: Cell<i32>,
    invalid: Cell<Option<usize>>,
    /// Controls the current state leaves out (the Python page's).
    hidden: RefCell<Vec<i32>>,
    update: RefCell<String>,
    release: RefCell<String>,
    storage: RefCell<Vec<(String, String, u64, bool)>>,
    storage_status: RefCell<String>,
    python: RefCell<PyPage>,
    apply: &'static dyn Fn(Values) -> Style,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.background.get());
            DeleteObject(self.entry.get());
            DeleteObject(self.fonts.0);
            DeleteObject(self.fonts.1);
            DeleteObject(self.fonts.2);
            DeleteObject(self.fonts.3);
        }
    }
}

/// Settings as GTK shows them: a rounded sheet over the dimmed window,
/// applying every change at once through `apply`, which returns the
/// restyled colors.
pub unsafe fn open(owner: HWND, values: Values, style: Style, apply: &dyn Fn(Values) -> Style) -> Values {
    let style = sheet_style(style);
    // The sheet is modal and gone before `open` returns, so the borrow
    // outlives every use.
    let apply: &'static dyn Fn(Values) -> Style = std::mem::transmute(apply);
    let state = Dialog {
        values: Cell::new(values),
        background: Cell::new(CreateSolidBrush(style.background)),
        entry: Cell::new(CreateSolidBrush(field_color(&style))),
        fonts: (
            derive_font(style.font, 150, FW_BOLD as i32),
            derive_font(style.font, 92, FW_NORMAL as i32),
            derive_font(style.font, 100, FW_BOLD as i32),
            derive_font(style.font, 100, FW_MEDIUM as i32),
        ),
        icons: RefCell::new(Icons::default()),
        style: Cell::new(style),
        chrome: Canvas::default(),
        page: Cell::new(0),
        scroll: Cell::new(0),
        extent: Cell::new(0),
        invalid: Cell::new(None),
        hidden: RefCell::new(Vec::new()),
        update: RefCell::new(crate::i18n::tr("This copy updates by hand: Reze shows new releases here, and you download them from GitHub.").to_owned()),
        release: RefCell::new(String::new()),
        storage: RefCell::new(Vec::new()),
        storage_status: RefCell::new(crate::i18n::tr("No inventory has been run.").to_owned()),
        python: RefCell::new(PyPage::default()),
        apply,
    };
    let dim = backdrop(owner);
    sheet(owner, &state);
    if !dim.is_null() {
        DestroyWindow(dim);
    }
    if let Some(busy) = &state.python.borrow().busy {
        busy.store(true, Ordering::Relaxed);
    }
    state.values.get()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn scale(hwnd: HWND, value: i32) -> i32 {
    value * GetDpiForWindow(hwnd).max(96) as i32 / 96
}

struct Layout {
    dialog: HWND,
    width: i32,
    height: i32,
}

impl Layout {
    unsafe fn new(dialog: HWND) -> Self {
        let mut bounds = RECT::default();
        GetClientRect(dialog, &mut bounds);
        let dpi = GetDpiForWindow(dialog).max(96) as i32;
        Self {
            dialog,
            width: bounds.right * 96 / dpi,
            height: bounds.bottom * 96 / dpi,
        }
    }

    unsafe fn place(&self, id: i32, x: i32, y: i32, w: i32, h: i32) {
        MoveWindow(
            GetDlgItem(self.dialog, id),
            scale(self.dialog, x),
            scale(self.dialog, y),
            scale(self.dialog, w.max(1)),
            scale(self.dialog, h),
            1,
        );
    }
}

/// Settings › Updates and Storage, as GTK's pages.
const RELEASES: i32 = 1747;
const STORAGE_SCAN: i32 = 1748;
/// The sheet's close button, top right, as GTK's.
const CLOSE: i32 = IDCANCEL;
const UPDATE_EVENT: u32 = WM_APP + 41;

const P_APPEARANCE: usize = 0;
const P_READING: usize = 1;
const P_WRITING: usize = 2;
const P_LANGUAGE: usize = 3;
const P_ACCESSIBILITY: usize = 4;
const P_UPDATES: usize = 6;
const P_STORAGE: usize = 7;
const P_AGENTS: usize = 8;
const P_SHORTCUTS: usize = 9;
const P_ABOUT: usize = 10;

/// The navigation column and the fixed header above the scrolling page,
/// in 96-DPI pixels.
const NAV_WIDTH: i32 = 248;
const HEADER: i32 = 64;
const SWITCH_WIDTH: i32 = 56;

/// One row of a settings card, as GTK's boxed rows: a label, an optional
/// help line, a control at the right edge and lines of controls below
/// (width 0 shares what is left of the line).
#[derive(Default)]
struct Row {
    label: String,
    help: String,
    value: String,
    right: Option<(i32, i32)>,
    lines: Vec<Vec<(i32, i32, i32)>>,
    grid: bool,
}

impl Row {
    fn new(label: &str, help: &str) -> Self {
        Self {
            label: crate::i18n::tr(label).to_owned(),
            help: crate::i18n::tr(help).to_owned(),
            ..Self::default()
        }
    }

    fn right(mut self, id: i32, width: i32) -> Self {
        self.right = Some((id, width));
        self
    }

    fn line(mut self, items: &[(i32, i32, i32)]) -> Self {
        self.lines.push(items.to_vec());
        self
    }
}

struct Group {
    heading: &'static str,
    rows: Vec<Row>,
}

fn segments(first: i32) -> [(i32, i32, i32); 4] {
    [(first, 0, 44), (first + 1, 0, 44), (first + 2, 0, 44), (first + 3, 0, 44)]
}

/// The first id of a segmented group the id belongs to.
fn segment_group(id: i32) -> Option<i32> {
    [WORKSPACE, STUDY, TEXT_SIZE].into_iter().find(|first| (*first..*first + 4).contains(&id))
}

fn is_choice(id: i32) -> bool {
    matches!(id, LOOK | 1644 | 1669)
}

/// GTK's sheet colors: rows a step darker than the sheet.
fn sheet_style(mut style: Style) -> Style {
    style.card = mix(style.background, style.text, 6);
    style
}

fn is_switch(id: i32) -> bool {
    (WRITING..WRITING + SWITCHES.len() as i32).contains(&id) || matches!(id, MOTION | 1666 | 1668)
}

fn is_edit(id: i32) -> bool {
    matches!(id, SEED | PY_SPEC)
}

/// The page as GTK lays it out: its introduction and its cards.
fn model(state: &Dialog, page: usize) -> (String, Vec<Group>) {
    let tr = crate::i18n::tr;
    let values = state.values.get();
    let switch = |index: i32, help: &str| Row::new(SWITCHES[index as usize], help).right(WRITING + index, SWITCH_WIDTH);
    let intro = |text: &str| tr(text).to_owned();
    match page {
        P_APPEARANCE => {
            let (_, name, kind) = SWATCHES[values.accent];
            let imported = values.preferences.imported_theme.then(accents::imported_name).flatten();
            let caption = imported.map_or_else(
                || format!("{name} · {}", accents::kind_label(kind)),
                |theme| format!("{theme} · {}", tr("Imported theme")),
            );
            let mut color = Row::new("Theme color", "");
            color.grid = true;
            color.help = format!(
                "{caption}\n\n{}",
                tr("Each color tints the whole app, paper included. System follows your desktop accent; multicolor palettes add a quiet background pattern.")
            );
            (
                intro("System follows your desktop colors. Fullscreen can have a different theme."),
                vec![
                    Group {
                        heading: "",
                        rows: vec![
                            Row::new("Workspace theme", "").line(&segments(WORKSPACE)),
                            Row::new("Fullscreen theme", "").line(&segments(STUDY)),
                            color,
                            Row::new("Custom color", "Type a #RRGGBB color to build the whole palette from it.").right(SEED, 150),
                            Row::new("Expressive motion", "Springy transitions. Off when Windows turns animations off.")
                                .right(MOTION + 3, SWITCH_WIDTH),
                        ],
                    },
                    Group {
                        heading: "Custom theme",
                        rows: vec![Row::new(
                            "Theme file",
                            "Import a Reze theme, or start one from the template and the authoring guide.",
                        )
                        .line(&[(THEME_IMPORT, 170, 36), (THEME_EXPORT, 240, 36), (THEME_GUIDE_BUTTON, 230, 36)])],
                    },
                ],
            )
        }
        P_READING => (
            String::new(),
            vec![
                Group {
                    heading: "",
                    rows: vec![
                        Row::new("Reading font", "Read and Live use it from the next start.")
                            .line(&[(FONT_IMPORT, 170, 36), (FONT_DEFAULT, 190, 36)]),
                        Row::new(&format!("{}: {}%", tr("Text size"), values.reading.text), "Text also follows the screen and Windows scaling.")
                            .line(&[(READING, 0, 36)]),
                        Row::new(&format!("{}: {}%", tr("Reading width"), values.reading.width), "Adapts to this window and fullscreen, without a fixed pixel limit.")
                            .line(&[(READING + 1, 0, 36)]),
                        Row::new(&format!("{}: {:.2}", tr("Vertical spacing"), values.reading.leading), "").line(&[(READING + 2, 0, 36)]),
                        Row::new(&format!("{}: {}%", tr("Touchpad scroll speed"), values.preferences.touchpad_speed), "")
                            .line(&[(TOUCHPAD, 0, 36)]),
                    ],
                },
                Group {
                    heading: "Pictures",
                    rows: vec![
                        Row::new("Images", "").right(LOOK, 250),
                        Row::new("Diagrams", "Auto recolours pictures and diagrams to the theme.").right(LOOK + 1, 250),
                        switch(12, "YouTube cards download their thumbnails from YouTube when shown. Off, they show a placeholder and nothing is fetched."),
                    ],
                },
            ],
        ),
        P_WRITING => (
            String::new(),
            vec![
                Group {
                    heading: "",
                    rows: vec![
                        switch(0, "Unsaved drafts are recovered either way. Welcome is shown only on first use."),
                        Row::new("New note location", "New notes stay recoverable until you choose a file. Empty untitled notes are discarded.")
                            .line(&[(NOTE_FOLDER, 0, 36)]),
                        switch(5, ""),
                        switch(9, ""),
                        switch(8, "Off by default. Vertically centers the active line in Source, Split and Live while typing."),
                    ],
                },
                Group {
                    heading: "Writing assistance",
                    rows: vec![
                        switch(6, "Repairs validated LaTeX and escaped Markdown in pasted text. Code, links and currency are protected."),
                        switch(7, "Uses the Windows spelling dictionaries. A note’s lang property (for example lang: de) overrides them."),
                        switch(10, "Repeated words and a/an checks in English."),
                        switch(1, "Typing an opening bracket, quote, backtick or $ adds its partner; typing it over a selection wraps the selection."),
                        switch(2, "A pasted YouTube link becomes a thumbnail card that opens the video."),
                        switch(3, "The rendered side follows the source as you scroll either one."),
                    ],
                },
                Group {
                    heading: "Math and zoom",
                    rows: vec![
                        switch(4, "Off by default: a wide equation scrolls sideways instead."),
                        switch(11, "When zoomed out, the page re-fits the window instead of leaving empty margins."),
                    ],
                },
            ],
        ),
        P_LANGUAGE => (
            intro("Notes can be written in any language and script. Right-to-left paragraphs (Arabic, Hebrew, Urdu) align on their own."),
            vec![Group {
                heading: "",
                rows: vec![
                    Row::new("Interface language", "Restart Reze to apply.").right(MOTION + 4, 260),
                    Row::new(
                        "Spell-check dictionaries",
                        "Reze checks spelling with the dictionaries of the languages added in Windows Settings › Time & language.",
                    ),
                ],
            }],
        ),
        P_ACCESSIBILITY => (
            intro("Every control can be reached with Tab and the arrow keys; Ctrl+, opens Settings. Screen readers announce buttons, switches and messages."),
            vec![Group {
                heading: "",
                rows: vec![
                    Row::new(
                        "Interface text size",
                        "Menus, buttons and settings grow with this and with Windows text scaling. Note text follows Reading › Text size. Applies on restart.",
                    )
                    .line(&segments(TEXT_SIZE)),
                    Row::new("Strong focus rings", "A thicker, fully opaque outline around whatever the keyboard focus is on.")
                        .right(MOTION + 1, SWITCH_WIDTH),
                    Row::new("Reduce motion", "Turns off springs, slides and fades. Also follows the Windows animation setting.")
                        .right(MOTION, SWITCH_WIDTH),
                ],
            }],
        ),
        PY_PAGE => {
            let python = state.python.borrow();
            let mut chips = Row::new("Popular", "");
            chips.lines.push((0..python::POPULAR.len() as i32).map(|i| (PY_CHIP + i, 96, 34)).collect());
            let mut chosen = Row::new("", "");
            chosen.help = python.status.clone();
            (
                intro("Run Python code blocks in your notes. Reze uses a Python you already have, or installs one only if you ask."),
                vec![
                    Group {
                        heading: "Python to use",
                        rows: vec![chosen
                            .line(&[(PY_LIST, 0, 128)])
                            .line(&[(PY_BROWSE, 220, 36), (PY_INSTALL, 170, 36), (PY_REMOVE_OWN, 220, 36)])],
                    },
                    Group {
                        heading: "Packages",
                        rows: vec![
                            Row::new("Install a package", "").line(&[(PY_SPEC, 0, 36), (PY_ADD, 120, 36)]),
                            chips,
                            Row::new(&format!("{} ({})", tr("Installed"), python.packages.len()), "")
                                .line(&[(PY_PACKAGES, 0, 200)])
                                .line(&[(PY_UPDATE, 110, 36), (PY_REMOVE, 110, 36), (PY_FIX, 250, 36)]),
                        ],
                    },
                ],
            )
        }
        P_UPDATES => {
            let mut status = Row::new("", "");
            status.label = state.update.borrow().clone();
            (
                format!(
                    "Reze {} (native Windows). {}",
                    env!("CARGO_PKG_VERSION"),
                    tr("Checking asks GitHub for the latest published release; nothing is downloaded or installed.")
                ),
                vec![Group {
                    heading: "",
                    rows: vec![status.line(&[(UPDATES, 200, 36), (RELEASES, 270, 36)])],
                }],
            )
        }
        P_STORAGE => {
            let mut rows = vec![{
                let mut scan = Row::new("App storage", "");
                scan.help = state.storage_status.borrow().clone();
                scan.line(&[(STORAGE_SCAN, 210, 36)])
            }];
            for (name, path, size, protected) in state.storage.borrow().iter() {
                let mut row = Row::new(name, "");
                row.help = path.clone();
                row.value = format!("{} · {}", human_size(*size), tr(if *protected { "Protected" } else { "Clearable" }));
                rows.push(row);
            }
            (
                intro("Inspect the data this app keeps. Notes, settings, fonts and agent sessions are protected; only regenerable caches can be cleared."),
                vec![Group { heading: "", rows }],
            )
        }
        P_AGENTS => (
            intro("Agents such as Claude connect to Reze over MCP, locally or through a cloud link."),
            vec![Group {
                heading: "",
                rows: vec![Row::new(
                    "Live Agent Access",
                    "Lets a connected agent list, read and edit your open tabs while Reze runs.",
                )
                .line(&[(AGENTS_OPEN, 220, 36)])],
            }],
        ),
        P_SHORTCUTS => (
            String::new(),
            vec![Group {
                heading: "",
                rows: SHORTCUTS
                    .iter()
                    .map(|(label, keys)| {
                        let mut row = Row::new(label, "");
                        row.value = (*keys).to_owned();
                        row
                    })
                    .collect(),
            }],
        ),
        _ => (
            String::new(),
            vec![Group {
                heading: "",
                rows: vec![Row::new(
                    concat!("Reze ", env!("CARGO_PKG_VERSION"), " (native Windows)"),
                    "Rendered natively with Direct2D and the Reze Typst engine: no web view. Preferences are kept in %LOCALAPPDATA%\\Reze. Formerly Super MD: your notes and settings carry over.",
                )],
            }],
        ),
    }
}

fn human_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", bytes as f64 / 1_073_741_824.0),
    }
}

/// What Reze keeps under %LOCALAPPDATA%\Reze, as GTK's Storage page; a
/// bounded walk, so a huge folder cannot stall the sheet.
fn inventory() -> (Vec<(String, String, u64, bool)>, usize) {
    fn size(path: &std::path::Path, budget: &mut usize) -> u64 {
        if *budget == 0 {
            return 0;
        }
        *budget -= 1;
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => std::fs::read_dir(path)
                .map(|entries| entries.flatten().map(|entry| size(&entry.path(), budget)).sum())
                .unwrap_or(0),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        }
    }
    let Some(root) = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|base| if base.join("Reze").is_dir() { base.join("Reze") } else { base.join("Super MD Native") })
        .filter(|root| root.is_dir())
    else {
        return (Vec::new(), 0);
    };
    let mut budget = 50_000;
    let mut found = Vec::new();
    let mut loose = 0;
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                loose += size(&path, &mut budget);
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let title = match name.as_str() {
                "fonts" => "Fonts".to_owned(),
                "python" | "env" => format!("Reze’s Python ({name})"),
                "envs" => "Note Python environments".to_owned(),
                _ => name.clone(),
            };
            found.push((title, path.display().to_string(), size(&path, &mut budget), true));
        }
    }
    found.sort();
    found.insert(0, ("Settings and session".to_owned(), root.display().to_string(), loose, true));
    (found, 50_000 - budget)
}

/// The page's rounded cards, texts and control places, in 96-DPI pixels
/// with the scroll applied, and the page's full height.
#[derive(Default)]
struct Placed {
    cards: Vec<(RECT, [i32; 4])>,
    texts: Vec<(RECT, String, u8)>,
    controls: Vec<(i32, RECT)>,
    logo: Option<RECT>,
    height: i32,
}

/// Text kinds: 0 label, 1 help, 2 group heading, 3 value at the right.
unsafe fn measure(hwnd: HWND, font: HFONT, text: &str, width: i32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let dc = GetDC(hwnd);
    let old = SelectObject(dc, font);
    let mut rect = RECT { left: 0, top: 0, right: scale(hwnd, width.max(1)), bottom: 0 };
    DrawTextW(dc, wide(text).as_ptr(), -1, &mut rect, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
    SelectObject(dc, old);
    ReleaseDC(hwnd, dc);
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    (rect.bottom * 96 + dpi - 1) / dpi
}

unsafe fn place(hwnd: HWND, state: &Dialog) -> Placed {
    let layout = Layout::new(hwnd);
    let page = state.page.get();
    let (intro, groups) = model(state, page);
    let left = NAV_WIDTH + 28;
    let width = (layout.width - left - 32).max(200);
    let rect = |x: i32, y: i32, w: i32, h: i32| RECT { left: x, top: y, right: x + w, bottom: y + h };
    let mut out = Placed::default();
    let mut y = HEADER - state.scroll.get();
    if !intro.is_empty() {
        let h = measure(hwnd, state.fonts.1, &intro, width);
        out.texts.push((rect(left, y, width, h), intro, 1));
        y += h + 16;
    }
    if page == P_ABOUT {
        out.logo = Some(rect(left, y, 72, 72));
        y += 88;
    }
    let hidden: Vec<i32> = state.hidden.borrow().clone();
    for mut group in groups {
        // Rows whose controls are all unavailable go, and so does an empty group.
        group.rows.retain(|row| {
            row.grid || row.lines.is_empty() || row.lines.iter().flatten().any(|(id, _, _)| !hidden.contains(id))
        });
        if group.rows.is_empty() {
            continue;
        }
        if !group.heading.is_empty() {
            y += 8;
            let heading = crate::i18n::tr(group.heading).to_owned();
            let h = measure(hwnd, state.fonts.2, &heading, width);
            out.texts.push((rect(left, y, width, h), heading, 2));
            y += h + 10;
        }
        let count = group.rows.len();
        for (index, row) in group.rows.into_iter().enumerate() {
            let inner = left + 18;
            let inner_width = width - 36;
            let reserve = match (&row.right, row.value.is_empty()) {
                (Some((_, w)), _) => w + 20,
                (None, false) => 220,
                _ => 0,
            };
            let text_width = (inner_width - reserve).max(120);
            let row_top = y;
            let first_text = out.texts.len();
            let mut cursor = y + 14;
            if !row.label.is_empty() {
                let h = measure(hwnd, state.style.get().font, &row.label, text_width);
                out.texts.push((rect(inner, cursor, text_width, h), row.label.clone(), 0));
                cursor += h + 2;
            }
            if !row.help.is_empty() && !row.grid {
                let h = measure(hwnd, state.fonts.1, &row.help, text_width);
                out.texts.push((rect(inner, cursor, text_width, h), row.help.clone(), 1));
                cursor += h;
            }
            let mut bottom = cursor;
            if row.grid || !row.lines.is_empty() {
                let mut line_y = if row.label.is_empty() && row.help.is_empty() { y + 14 } else { cursor + 10 };
                if row.grid {
                    let (per_row, rows) = swatch_grid(inner_width + 10);
                    for index in 0..SWATCHES.len() as i32 {
                        out.controls.push((
                            SWATCH + index,
                            rect(inner + (index % per_row) * SWATCH_STEP, line_y + (index / per_row) * SWATCH_STEP, SWATCH_SIDE, SWATCH_SIDE),
                        ));
                    }
                    line_y += rows * SWATCH_STEP + 2;
                    let h = measure(hwnd, state.fonts.1, &row.help, inner_width);
                    out.texts.push((rect(inner, line_y, inner_width, h), row.help.clone(), 1));
                    line_y += h + 8;
                }
                let hidden = state.hidden.borrow();
                for line in &row.lines {
                    let line: Vec<_> = line.iter().filter(|(id, _, _)| !hidden.contains(id)).collect();
                    if line.is_empty() {
                        continue;
                    }
                    let gap = if line.iter().all(|(id, w, _)| *w == 0 && segment_group(*id).is_some()) { 2 } else { 8 };
                    let fixed: i32 = line.iter().map(|(_, w, _)| *w).sum();
                    let shares = line.iter().filter(|(_, w, _)| *w == 0).count() as i32;
                    let share = if shares > 0 {
                        ((inner_width - fixed - gap * (line.len() as i32 - 1)) / shares).max(60)
                    } else {
                        0
                    };
                    let mut x = inner;
                    let mut tallest = 0;
                    for &&(id, w, h) in &line {
                        let w = if w == 0 { share } else { w };
                        if x + w > inner + inner_width && x > inner {
                            x = inner;
                            line_y += tallest + 8;
                            tallest = 0;
                        }
                        out.controls.push((id, rect(x, line_y, w, h)));
                        x += w + gap;
                        tallest = tallest.max(h);
                    }
                    line_y += tallest + 8;
                }
                bottom = line_y - 8;
            }
            let control_height = row.right.map_or(0, |(id, _)| if is_switch(id) { 32 } else { 40 });
            let text_height = cursor - (y + 14);
            bottom = bottom.max(y + 14 + control_height) + 14;
            // A one-line row centres its text against its control, as GTK's.
            if row.lines.is_empty() && !row.grid {
                let shift = (bottom - row_top - 28 - text_height) / 2;
                if shift > 0 {
                    for text in &mut out.texts[first_text..] {
                        text.0.top += shift;
                        text.0.bottom += shift;
                    }
                }
            }
            if let Some((id, w)) = row.right {
                let middle = (row_top + bottom) / 2;
                out.controls.push((id, rect(left + width - 18 - w, middle - control_height / 2, w, control_height)));
            } else if !row.value.is_empty() {
                out.texts.push((rect(left + width - 18 - 200, row_top, 200, bottom - row_top), row.value.clone(), 3));
            }
            // Separate tiles: round outer corners, tight inner ones, 2 px apart.
            let upper = if index == 0 { 24 } else { 6 };
            let lower = if index + 1 == count { 24 } else { 6 };
            out.cards.push((rect(left, row_top, width, bottom - row_top), [upper, upper, lower, lower]));
            y = bottom;
            if index + 1 < count {
                y += 2;
            }
        }
        y += 16;
    }
    out.height = y + state.scroll.get() + 16;
    out
}

unsafe fn position(hwnd: HWND) {
    let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog).as_ref() else {
        return;
    };
    let layout = Layout::new(hwnd);
    let step = ((layout.height - 88) / PAGES.len() as i32).min(52);
    for i in 0..PAGES.len() as i32 {
        layout.place(NAV + i, 14, 76 + i * step, NAV_WIDTH - 28, step - 4);
    }
    layout.place(CLOSE, layout.width - 54, 14, 40, 40);
    let placed = place(hwnd, state);
    // Keep the page inside its scroll range after a resize or a shorter page.
    let room = layout.height - HEADER;
    let limit = (placed.height - HEADER - room).max(0);
    if state.scroll.get() > limit {
        state.scroll.set(limit);
        return position(hwnd);
    }
    state.extent.set(placed.height);
    let mut child = GetWindow(hwnd, GW_CHILD);
    while !child.is_null() {
        let id = GetDlgCtrlID(child);
        if !(NAV..NAV + PAGES.len() as i32).contains(&id) && id != CLOSE {
            match placed.controls.iter().find(|(control, _)| *control == id) {
                Some((_, r)) if r.top >= HEADER - 2 && r.bottom <= layout.height => {
                    // Edits sit inside a painted field; combos drop their list below.
                    let (x, y, w, h) = if is_edit(id) {
                        (r.left + 12, r.top + (r.bottom - r.top - 20) / 2, r.right - r.left - 24, 20)
                    } else {
                        (r.left, r.top, r.right - r.left, r.bottom - r.top)
                    };
                    layout.place(id, x, y, w, h);
                    ShowWindow(child, SW_SHOWNA);
                }
                _ => {
                    ShowWindow(child, SW_HIDE);
                }
            }
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn change_page(hwnd: HWND, state: &Dialog, page: usize) {
    state.page.set(page);
    state.scroll.set(0);
    if page == PY_PAGE {
        py_buttons(hwnd, state);
        if state.python.borrow().found.is_empty() && state.python.borrow().busy.is_none() {
            py_refresh(hwnd, state);
        }
    }
    position(hwnd);
    for i in 0..PAGES.len() as i32 {
        InvalidateRect(GetDlgItem(hwnd, NAV + i), null(), 0);
    }
}

/// Live settings, as GTK: every change applies at once and restyles the
/// sheet; an invalid number waits, marked, until it is fixed.
unsafe fn commit(hwnd: HWND, state: &Dialog) {
    match values(hwnd, state.values.get()) {
        Ok(new_values) => {
            let was = state.invalid.replace(None);
            state.values.set(new_values);
            let style = sheet_style((state.apply)(new_values));
            let old = state.style.get();
            let recolored = (old.background, old.card, old.text, old.accent, old.dark)
                != (style.background, style.card, style.text, style.accent, style.dark);
            state.style.set(style);
            if recolored {
                restyle(hwnd, state);
            } else if was.is_some() {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        Err((page, _)) => {
            state.invalid.set(Some(page));
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let channel = |shift: u32| {
        let (x, y) = ((a >> shift) & 255, (b >> shift) & 255);
        ((x * (100 - percent) + y * percent) / 100) << shift
    };
    channel(0) | channel(8) | channel(16)
}

/// New brushes and the DWM edge for the current style, then a full repaint.
unsafe fn restyle(hwnd: HWND, state: &Dialog) {
    let style = state.style.get();
    DeleteObject(state.background.replace(CreateSolidBrush(style.background)));
    DeleteObject(state.entry.replace(CreateSolidBrush(field_color(&style))));
    let edge = mix(style.background, style.text, 16);
    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
        hwnd,
        windows_sys::Win32::Graphics::Dwm::DWMWA_BORDER_COLOR as u32,
        (&edge as *const u32).cast(),
        4,
    );
    RedrawWindow(hwnd, null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
}

fn field_color(style: &Style) -> u32 {
    mix(style.card, style.text, 8)
}

unsafe fn sheet_paint(hwnd: HWND, state: &Dialog) {
    let style = state.style.get();
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut area = RECT::default();
    GetClientRect(hwnd, &mut area);
    let placed = place(hwnd, state);
    let s = |value: i32| scale(hwnd, value);
    let scaled = |r: &RECT| RECT { left: s(r.left), top: s(r.top), right: s(r.right), bottom: s(r.bottom) };
    let header = s(HEADER);
    let muted = mix(style.text, style.card, 30);
    let _ = state.chrome.paint(dc, area, style.background, |canvas| {
        for (card, radii) in &placed.cards {
            canvas.corners(scaled(card), radii.map(|r| s(r) as f32), style.card);
        }
        // Shortcut keys sit in tonal chips.
        if state.page.get() == P_SHORTCUTS {
            for (r, text, kind) in &placed.texts {
                if *kind == 3 {
                    let old = SelectObject(dc, state.fonts.1);
                    let mut size = windows_sys::Win32::Foundation::SIZE::default();
                    let units: Vec<u16> = text.encode_utf16().collect();
                    GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut size);
                    SelectObject(dc, old);
                    let r = scaled(r);
                    let middle = (r.top + r.bottom) / 2;
                    canvas.rounded(
                        RECT { left: r.right - size.cx - s(28), top: middle - s(15), right: r.right + s(4), bottom: middle + s(15) },
                        s(10) as f32,
                        field_color(&style),
                        None,
                    );
                }
            }
        }
        for (id, r) in &placed.controls {
            if is_edit(*id) {
                let invalid = state.invalid.get() == Some(state.page.get()) && GetFocus() != GetDlgItem(hwnd, *id);
                canvas.rounded(
                    scaled(r),
                    s(10) as f32,
                    field_color(&style),
                    Some(if invalid { style.accent } else { mix(style.card, style.text, 22) }),
                );
            }
        }
        // The fixed header covers what scrolled under it; then the divider.
        canvas.rounded(RECT { left: s(NAV_WIDTH), top: 0, right: area.right, bottom: header }, 0.0, style.background, None);
        canvas.rounded(
            RECT { left: s(NAV_WIDTH), top: 0, right: s(NAV_WIDTH) + s(1).max(1), bottom: area.bottom },
            0.0,
            mix(style.background, style.text, 12),
            None,
        );
        if let Some(logo) = placed.logo.filter(|logo| logo.top >= HEADER) {
            let mark = if style.dark { include_str!("../reze-mark-dark.svg") } else { include_str!("../reze-mark.svg") };
            canvas.svg(scaled(&logo), mark);
        }
    });
    SetBkMode(dc, TRANSPARENT as i32);
    let old = SelectObject(dc, state.fonts.0);
    SetTextColor(dc, style.text);
    let mut title = RECT { left: s(26), top: s(18), right: s(NAV_WIDTH - 10), bottom: s(62) };
    DrawTextW(dc, wide(crate::i18n::tr("Settings")).as_ptr(), -1, &mut title, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
    SelectObject(dc, state.fonts.2);
    SetTextColor(dc, style.accent);
    let page = state.page.get();
    let mut heading = RECT { left: s(NAV_WIDTH + 28), top: s(18), right: area.right - s(70), bottom: s(54) };
    DrawTextW(dc, wide(crate::i18n::tr(PAGES[page].0)).as_ptr(), -1, &mut heading, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
    IntersectClipRect(dc, s(NAV_WIDTH + 1), header, area.right, area.bottom);
    for (r, text, kind) in &placed.texts {
        let (font, color, format) = match kind {
            0 => (state.fonts.3, style.text, DT_WORDBREAK),
            1 => (state.fonts.1, muted, DT_WORDBREAK),
            2 => (state.fonts.2, style.accent, DT_WORDBREAK),
            _ if page == P_SHORTCUTS => (state.fonts.1, style.text, DT_RIGHT | DT_SINGLELINE | DT_VCENTER),
            _ => (state.fonts.1, muted, DT_RIGHT | DT_SINGLELINE | DT_VCENTER),
        };
        SelectObject(dc, font);
        SetTextColor(dc, color);
        let mut target = scaled(r);
        if *kind == 3 && page == P_SHORTCUTS {
            target.right -= s(12);
        }
        DrawTextW(dc, wide(text).as_ptr(), -1, &mut target, format | DT_NOPREFIX);
    }
    if state.invalid.get() == Some(page) {
        let error = if page == P_APPEARANCE {
            "Enter a six-digit hex color."
        } else {
            "Use 50–200% text, 50–150% width, 1.15–2.20 spacing and 25–400% scroll speed."
        };
        SelectObject(dc, state.fonts.2);
        SetTextColor(dc, style.accent);
        let mut bar = RECT { left: s(NAV_WIDTH + 28), top: area.bottom - s(40), right: area.right - s(24), bottom: area.bottom - s(10) };
        DrawTextW(dc, wide(crate::i18n::tr(error)).as_ptr(), -1, &mut bar, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    }
    SelectObject(dc, old);
    EndPaint(hwnd, &paint);
}

/// Dim the main window behind the sheet, as GTK's modal backdrop.
unsafe fn backdrop(owner: HWND) -> HWND {
    use windows_sys::Win32::Graphics::Dwm::*;
    static CLASS: std::sync::Once = std::sync::Once::new();
    let instance = GetModuleHandleW(null());
    CLASS.call_once(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: windows_sys::w!("RezeSheetBackdrop"),
            hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
    });
    let mut frame = RECT::default();
    if DwmGetWindowAttribute(owner, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut frame as *mut RECT).cast(), std::mem::size_of::<RECT>() as u32) != 0 {
        GetWindowRect(owner, &mut frame);
    }
    let dim = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        windows_sys::w!("RezeSheetBackdrop"),
        null(),
        WS_POPUP,
        frame.left,
        frame.top,
        frame.right - frame.left,
        frame.bottom - frame.top,
        owner,
        std::ptr::null_mut(),
        instance,
        null(),
    );
    if dim.is_null() {
        return dim;
    }
    SetLayeredWindowAttributes(dim, 0, 118, LWA_ALPHA);
    let corners = DWMWCP_ROUND;
    DwmSetWindowAttribute(dim, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&corners as *const i32).cast(), 4);
    ShowWindow(dim, SW_SHOWNOACTIVATE);
    dim
}

/// A captionless modal sheet: the dialog manager's keyboard handling with
/// GTK's look (rounded, no title bar).
unsafe fn sheet(owner: HWND, state: &Dialog) -> isize {
    let mut storage = [0u32; 8];
    let words = std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast::<u16>(), 16);
    let style = WS_POPUP | WS_CLIPCHILDREN;
    words[0] = style as u16;
    words[1] = (style >> 16) as u16;
    words[7] = 380;
    words[8] = 232;
    DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        storage.as_ptr().cast::<DLGTEMPLATE>(),
        owner,
        Some(proc),
        (state as *const Dialog) as isize,
    )
}

unsafe fn derive_font(base: HFONT, percent: i32, weight: i32) -> HFONT {
    let mut log: LOGFONTW = std::mem::zeroed();
    GetObjectW(base, std::mem::size_of::<LOGFONTW>() as i32, (&mut log as *mut LOGFONTW).cast());
    log.lfHeight = log.lfHeight * percent / 100;
    log.lfWeight = weight;
    CreateFontIndirectW(&log)
}

/// Draw a GTK switch: an accent track with the knob right when on, an
/// outlined track with a small knob left when off.
unsafe fn draw_switch(state: &Dialog, item: &DRAWITEMSTRUCT, on: bool) {
    let style = state.style.get();
    let r = item.rcItem;
    let height = (r.bottom - r.top).min((r.right - r.left) * 6 / 10);
    let track = RECT { left: r.right - height * 18 / 10, top: r.top + (r.bottom - r.top - height) / 2, right: r.right, bottom: 0 };
    let track = RECT { bottom: track.top + height, ..track };
    let focus = item.itemState & ODS_FOCUS != 0;
    let outline = mix(style.card, style.text, 45);
    let _ = state.chrome.paint(item.hDC, r, style.card, |canvas| {
        if on {
            canvas.pill(track, style.accent, focus.then_some(style.text));
            let knob = height * 7 / 10;
            let gap = (height - knob) / 2;
            canvas.pill(
                RECT { left: track.right - gap - knob, top: track.top + gap, right: track.right - gap, bottom: track.top + gap + knob },
                style.on_accent,
                None,
            );
        } else {
            canvas.pill(track, field_color(&style), Some(if focus { style.text } else { outline }));
            let knob = height / 2;
            let gap = (height - knob) / 2;
            canvas.pill(
                RECT { left: track.left + gap, top: track.top + gap, right: track.left + gap + knob, bottom: track.top + gap + knob },
                outline,
                None,
            );
        }
    });
}

unsafe fn values(hwnd: HWND, mut values: Values) -> Result<Values, (usize, i32)> {
    let text = |id| {
        let mut buffer = [0u16; 24];
        let len = GetDlgItemTextW(hwnd, id, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..len as usize])
    };
    let seed = text(SEED);
    values.seed = if seed.trim().is_empty() {
        None
    } else {
        let seed = seed.trim();
        let hex = seed.strip_prefix('#').unwrap_or(seed);
        Some(
            (hex.len() == 6)
                .then(|| u32::from_str_radix(hex, 16).ok())
                .flatten()
                .ok_or((0, SEED))?,
        )
    };
    let slid = |id| GetWindowLongPtrW(GetDlgItem(hwnd, id), GWLP_USERDATA) as u32;
    values.reading = Reading {
        size: values.reading.size,
        text: slid(READING),
        width: slid(READING + 1),
        leading: slid(READING + 2) as f32 / 100.0,
    };
    let checked = |id| GetWindowLongPtrW(GetDlgItem(hwnd, id), GWLP_USERDATA) != 0;
    values.preferences.restore_tabs = checked(WRITING);
    values.preferences.auto_pair = checked(WRITING + 1);
    values.preferences.youtube_cards = checked(WRITING + 2);
    values.preferences.split_sync = checked(WRITING + 3);
    values.preferences.break_equations = checked(WRITING + 4);
    values.preferences.autosave = checked(WRITING + 5);
    values.preferences.latex_autofix = checked(WRITING + 6);
    values.preferences.spell_check = checked(WRITING + 7);
    values.preferences.typewriter = checked(WRITING + 8);
    values.preferences.restore_positions = checked(WRITING + 9);
    values.preferences.grammar_check = checked(WRITING + 10);
    values.preferences.refit_zoom_out = checked(WRITING + 11);
    values.preferences.web_previews = checked(WRITING + 12);
    let choice = |id| GetWindowLongPtrW(GetDlgItem(hwnd, id), GWLP_USERDATA).clamp(0, LOOKS.len() as isize - 1) as u8;
    values.preferences.image_appearance = choice(LOOK);
    values.preferences.touchpad_speed = slid(TOUCHPAD);
    values.preferences.svg_appearance = choice(LOOK + 1);
    values.preferences.reduce_motion = checked(MOTION);
    values.preferences.strong_focus = checked(MOTION + 1);
    values.preferences.expressive_motion = checked(MOTION + 3);
    values.preferences.language = GetWindowLongPtrW(GetDlgItem(hwnd, MOTION + 4), GWLP_USERDATA)
        .clamp(0, crate::i18n::LANGUAGES.len() as isize) as u8;
    Ok(values)
}

unsafe fn install(hwnd: HWND, state: &Dialog) {
    let owner = GetWindow(hwnd, GW_OWNER);
    let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let mut frame = RECT::default();
    GetWindowRect(owner, &mut frame);
    // GTK's sheet: 1040 x 720 at most, inside the window when it can be.
    let width = scale(hwnd, 1040)
        .min(frame.right - frame.left - scale(hwnd, 48))
        .max(scale(hwnd, 720))
        .min(work.right - work.left - 16);
    let height = scale(hwnd, 720)
        .min(frame.bottom - frame.top - scale(hwnd, 48))
        .max(scale(hwnd, 560))
        .min(work.bottom - work.top - 16);
    let x = ((frame.left + frame.right - width) / 2).clamp(work.left, work.right - width);
    let y = ((frame.top + frame.bottom - height) / 2).clamp(work.top, work.bottom - height);
    SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER);
    {
        use windows_sys::Win32::Graphics::Dwm::*;
        let corners = DWMWCP_ROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&corners as *const i32).cast(), 4);
    }
    restyle(hwnd, state);

    let instance = GetModuleHandleW(null());
    let add = |id, class, title: &str, style| {
        let control = CreateWindowExW(
            0,
            class,
            wide(crate::i18n::tr(title)).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
            0,
            0,
            0,
            0,
            hwnd,
            id as HMENU,
            instance,
            null(),
        );
        SendMessageW(control, WM_SETFONT, state.style.get().font as usize, 1);
        control
    };
    let button = |id, name| add(id, windows_sys::w!("BUTTON"), name, BS_OWNERDRAW as u32);
    button(CLOSE, "Close settings");
    for (index, (label, _)) in PAGES.iter().enumerate() {
        button(NAV + index as i32, label);
    }
    for (index, (_, label)) in OPTIONS.iter().enumerate() {
        for group in [WORKSPACE, STUDY] {
            button(group + index as i32, label);
        }
    }
    for (index, (_, label, _)) in SWATCHES.iter().enumerate() {
        button(SWATCH + index as i32, label);
    }
    let current = state.values.get();
    let seed = current
        .seed
        .map_or_else(String::new, |value| format!("#{value:06X}"));
    let field = add(SEED, windows_sys::w!("EDIT"), &seed, ES_AUTOHSCROLL as u32);
    SendMessageW(field, EM_LIMITTEXT, 7, 0);
    SendMessageW(field, 0x1501, 0, windows_sys::w!("#RRGGBB") as isize);
    slider(hwnd, READING, current.reading.text as i32);
    slider(hwnd, READING + 1, current.reading.width as i32);
    slider(hwnd, READING + 2, (current.reading.leading * 100.0).round() as i32);
    // Switches are owner drawn, as GTK's; the state lives in the control.
    let toggle = |id, title, active: bool| {
        let control = add(id, windows_sys::w!("BUTTON"), title, BS_OWNERDRAW as u32);
        SetWindowLongPtrW(control, GWLP_USERDATA, isize::from(active));
    };
    let prefs = current.preferences;
    for (i, (title, active)) in SWITCHES
        .iter()
        .zip([
            prefs.restore_tabs,
            prefs.auto_pair,
            prefs.youtube_cards,
            prefs.split_sync,
            prefs.break_equations,
            prefs.autosave,
            prefs.latex_autofix,
            prefs.spell_check,
            prefs.typewriter,
            prefs.restore_positions,
            prefs.grammar_check,
            prefs.refit_zoom_out,
            prefs.web_previews,
        ])
        .enumerate()
    {
        toggle(WRITING + i as i32, title, active);
    }
    toggle(MOTION, "Reduce motion", prefs.reduce_motion);
    toggle(MOTION + 1, "Strong focus rings", prefs.strong_focus);
    toggle(MOTION + 3, "Expressive motion", prefs.expressive_motion);
    // Pill dropdowns: the choice lives in the control.
    for (id, value) in [
        (MOTION + 4, prefs.language),
        (LOOK, prefs.image_appearance.min(4)),
        (LOOK + 1, prefs.svg_appearance.min(4)),
    ] {
        let control = button(id, "");
        SetWindowLongPtrW(control, GWLP_USERDATA, value as isize);
    }
    for (index, title) in ["Default", "Large", "Larger", "Largest"].iter().enumerate() {
        button(TEXT_SIZE + index as i32, title);
    }
    slider(hwnd, TOUCHPAD, prefs.touchpad_speed as i32);
    // Lists draw their own rows: choice rows with a check, as GTK's.
    let list_style = (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32 | WS_VSCROLL;
    add(PY_LIST, windows_sys::w!("LISTBOX"), "", list_style);
    let folder_label = note_folder_label();
    button(PY_BROWSE, "Choose another Python…");
    button(NOTE_FOLDER, &folder_label);
    button(THEME_EXPORT, "Export theme template…");
    button(THEME_IMPORT, "Import theme…");
    button(FONT_IMPORT, "Import font…");
    button(FONT_DEFAULT, "Use default font");
    button(UPDATES, "Check for updates…");
    button(AGENTS_OPEN, "Connect an agent…");
    button(THEME_GUIDE_BUTTON, "Theme authoring guide…");
    button(PY_INSTALL, "Install Python");
    button(PY_REMOVE_OWN, "Remove Reze's Python");
    let spec = add(PY_SPEC, windows_sys::w!("EDIT"), "", ES_AUTOHSCROLL as u32);
    SendMessageW(spec, EM_LIMITTEXT, 120, 0);
    SendMessageW(
        spec,
        0x1501,
        0,
        windows_sys::w!("Package name, e.g. pandas") as isize,
    );
    button(PY_ADD, "Install");
    for (i, name) in python::POPULAR.iter().enumerate() {
        button(PY_CHIP + i as i32, name);
    }
    add(PY_PACKAGES, windows_sys::w!("LISTBOX"), "", list_style);
    button(PY_UPDATE, "Update");
    button(PY_REMOVE, "Remove");
    button(PY_FIX, "Make a private environment");
    button(RELEASES, "Open latest release on GitHub");
    button(STORAGE_SCAN, "Inspect app storage");
    a11y::install(hwnd);
    position(hwnd);
    change_page(hwnd, state, 0);
    SetFocus(GetDlgItem(hwnd, NAV));
}

unsafe extern "system" fn proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
        install(hwnd, &*(l as *const Dialog));
        return 0;
    }
    let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog).as_ref() else {
        return 0;
    };
    let style = &state.style.get();
    match message {
        WM_SIZE => position(hwnd),
        WM_ERASEBKGND => return 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLORDLG | WM_CTLCOLORBTN => {
            SetTextColor(w as HDC, style.text);
            SetBkColor(w as HDC, style.background);
            return state.background.get() as isize;
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            SetTextColor(w as HDC, style.text);
            SetBkColor(w as HDC, field_color(style));
            return state.entry.get() as isize;
        }
        WM_PAINT => sheet_paint(hwnd, state),
        WM_DRAWITEM if l != 0 => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let id = item.CtlID as i32;
            let values = state.values.get();
            if item.CtlType == windows_sys::Win32::UI::Controls::ODT_LISTBOX {
                draw_list_row(state, item);
                return 1;
            }
            if (SWATCH..SWATCH + SWATCHES.len() as i32).contains(&id) {
                let index = (id - SWATCH) as usize;
                let mut svg = accents::swatch_svg(
                    index,
                    index == values.accent && !values.preferences.imported_theme,
                    values.seed,
                    style.system,
                    style.dark,
                    rgb_of(style.card),
                    rgb_of(style.text),
                );
                let chosen = index == values.accent && !values.preferences.imported_theme;
                if item.itemState & ODS_FOCUS != 0 || chosen {
                    let radius = if index == values.accent { 15 } else { 22 };
                    svg = svg.replace(
                        "</svg>",
                        &format!(
                            r##"<rect x="1.5" y="1.5" width="41" height="41" rx="{radius}" fill="none" stroke="#{:06x}" stroke-width="2"/></svg>"##,
                            rgb_of(style.accent)
                        ),
                    );
                }
                let _ = state
                    .chrome
                    .paint(item.hDC, item.rcItem, style.card, |canvas| {
                        canvas.svg(item.rcItem, &svg);
                    });
                return 1;
            }
            if is_switch(id) {
                draw_switch(state, item, GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) != 0);
                return 1;
            }
            if id == CLOSE {
                let focus = item.itemState & ODS_FOCUS != 0 && item.itemState & 0x200 == 0;
                let _ = state.chrome.paint(item.hDC, item.rcItem, style.background, |canvas| {
                    canvas.pill(item.rcItem, mix(style.background, style.text, 8), focus.then_some(style.text));
                });
                let size = scale(hwnd, 20);
                let r = item.rcItem;
                state.icons.borrow_mut().draw(
                    Icon::Close,
                    item.hDC,
                    (r.left + r.right - size) / 2,
                    (r.top + r.bottom - size) / 2,
                    size,
                    style.text,
                    mix(style.background, style.text, 8),
                );
                return 1;
            }
            let navigation = (NAV..NAV + PAGES.len() as i32).contains(&id);
            let selected = match id {
                WORKSPACE..=1603 => OPTIONS[(id - WORKSPACE) as usize].0 == values.theme,
                STUDY..=1607 => OPTIONS[(id - STUDY) as usize].0 == values.fullscreen,
                TEXT_SIZE..=1753 => (id - TEXT_SIZE) as u8 == values.preferences.interface_size.min(3),
                _ => navigation && (id - NAV) as usize == state.page.get(),
            };
            let segment = segment_group(id);
            let choice = is_choice(id);
            // GTK: the chosen page on a tonal pill, the chosen segment on the
            // accent, buttons on the secondary container, one filled action.
            let (fill, text) = match (navigation, selected) {
                (true, true) => (style.secondary, style.on_secondary),
                (true, false) => (style.background, style.text),
                (false, true) => (style.accent, style.on_accent),
                _ if segment.is_some() || choice => (field_color(style), style.text),
                _ if id == PY_FIX => (style.accent, style.on_accent),
                _ => (style.secondary, style.on_secondary),
            };
            let backdrop = if navigation { style.background } else { style.card };
            // The chosen page shows by its fill; a ring would only repeat it.
            let focus = item.itemState & ODS_FOCUS != 0 && item.itemState & 0x200 == 0 && !(navigation && selected);
            let _ = state
                .chrome
                .paint(item.hDC, item.rcItem, backdrop, |canvas| match segment {
                    // One connected group: round outside, tight inside; the
                    // chosen segment a full pill.
                    Some(first) if !selected => {
                        let (outer, inner) = (scale(hwnd, 22) as f32, scale(hwnd, 10) as f32);
                        let radii = match id - first {
                            0 => [outer, inner, inner, outer],
                            3 => [inner, outer, outer, inner],
                            _ => [inner; 4],
                        };
                        canvas.corners(item.rcItem, radii, fill);
                        if focus {
                            canvas.rounded(item.rcItem, inner, fill, Some(text));
                        }
                    }
                    _ => canvas.pill(item.rcItem, fill, focus.then_some(text)),
                });
            let previous = SelectObject(item.hDC, style.font);
            SetBkMode(item.hDC, TRANSPARENT as i32);
            SetTextColor(item.hDC, text);
            let mut caption = [0u16; 64];
            let mut count = GetWindowTextW(item.hwndItem, caption.as_mut_ptr(), caption.len() as i32);
            let mut rect = item.rcItem;
            if choice {
                let index = GetWindowLongPtrW(item.hwndItem, GWLP_USERDATA) as usize;
                let label: Vec<u16> = choices(id).get(index).cloned().unwrap_or_default().encode_utf16().take(63).collect();
                caption[..label.len()].copy_from_slice(&label);
                count = label.len() as i32;
                let size = scale(hwnd, 18);
                state.icons.borrow_mut().draw(
                    Icon::Caret,
                    item.hDC,
                    rect.right - scale(hwnd, 16) - size,
                    (rect.top + rect.bottom - size) / 2,
                    size,
                    text,
                    fill,
                );
                rect.left += scale(hwnd, 18);
                rect.right -= scale(hwnd, 40);
            }
            let align = if choice {
                DT_LEFT
            } else if navigation {
                let size = scale(hwnd, 20);
                state.icons.borrow_mut().draw(
                    PAGES[(id - NAV) as usize].1,
                    item.hDC,
                    rect.left + scale(hwnd, 14),
                    (rect.top + rect.bottom - size) / 2,
                    size,
                    if selected { style.accent } else { text },
                    fill,
                );
                rect.left += scale(hwnd, 48);
                DT_LEFT
            } else {
                DT_CENTER
            };
            DrawTextW(
                item.hDC,
                caption.as_ptr(),
                count,
                &mut rect,
                align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            SelectObject(item.hDC, previous);
            return 1;
        }
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) as u16 as i16) as i32;
            let layout = Layout::new(hwnd);
            let limit = (state.extent.get() - layout.height).max(0);
            let next = (state.scroll.get() - delta * 60 / 120).clamp(0, limit);
            if next != state.scroll.get() {
                state.scroll.set(next);
                position(hwnd);
            }
            return 1;
        }
        UPDATE_EVENT if l != 0 => {
            let answer = *Box::from_raw(l as *mut Result<Option<(String, String)>, String>);
            let tr = crate::i18n::tr;
            let text = match answer {
                Ok(Some((latest, page))) => {
                    *state.release.borrow_mut() = page;
                    SetDlgItemTextW(hwnd, RELEASES, wide(&format!("{} {latest}", tr("Download Reze"))).as_ptr());
                    format!("{} {}", tr("Reze"), tr("{latest} is available.").replace("{latest}", &latest))
                }
                Ok(None) => tr("You have the latest version ({version}).").replace("{version}", env!("CARGO_PKG_VERSION")),
                Err(reason) => reason,
            };
            *state.update.borrow_mut() = text;
            SetDlgItemTextW(hwnd, UPDATES, wide(tr("Check for updates")).as_ptr());
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(GetDlgItem(hwnd, UPDATES), 1);
            position(hwnd);
            return 1;
        }
        WM_COMMAND if (w & 0xffff) as i32 == RELEASES && (w >> 16) == 0 => {
            let page = state.release.borrow().clone();
            let page = if page.starts_with("https://github.com/") { page } else { "https://github.com/YashMahawa/reze/releases".to_owned() };
            windows_sys::Win32::UI::Shell::ShellExecuteW(hwnd, windows_sys::w!("open"), wide(&page).as_ptr(), null(), null(), SW_SHOWNORMAL);
            return 1;
        }
        WM_COMMAND if (w & 0xffff) as i32 == STORAGE_SCAN && (w >> 16) == 0 => {
            let (found, scanned) = inventory();
            *state.storage_status.borrow_mut() = if found.is_empty() {
                crate::i18n::tr("Reze has not stored anything on this computer yet.").to_owned()
            } else {
                crate::i18n::tr("Inventory complete · {scanned} entries checked").replace("{scanned}", &scanned.to_string())
            };
            *state.storage.borrow_mut() = found;
            position(hwnd);
            return 1;
        }
        WM_COMMAND if is_switch((w & 0xffff) as i32) && matches!((w >> 16) as u32, BN_CLICKED | BN_DOUBLECLICKED) => {
            let control = GetDlgItem(hwnd, (w & 0xffff) as i32);
            let on = GetWindowLongPtrW(control, GWLP_USERDATA) == 0;
            SetWindowLongPtrW(control, GWLP_USERDATA, isize::from(on));
            InvalidateRect(control, null(), 0);
            commit(hwnd, state);
            return 1;
        }
        WM_MEASUREITEM if l != 0 => {
            let item = &mut *(l as *mut windows_sys::Win32::UI::Controls::MEASUREITEMSTRUCT);
            item.itemHeight = scale(hwnd, 40) as u32;
            return 1;
        }
        WM_COMMAND if (w >> 16) == SLIDER_MOVED => {
            // Live labels while dragging; the change applies on release.
            if let Ok(preview) = values(hwnd, state.values.get()) {
                state.values.set(preview);
            }
            position(hwnd);
            return 1;
        }
        WM_COMMAND if (w >> 16) == SLIDER_DONE => {
            commit(hwnd, state);
            position(hwnd);
            return 1;
        }
        WM_COMMAND if is_choice((w & 0xffff) as i32) && (w >> 16) == 0 => {
            choose(hwnd, state, (w & 0xffff) as i32);
            return 1;
        }
        WM_COMMAND if is_edit((w & 0xffff) as i32) && (w & 0xffff) as i32 != PY_SPEC && (w >> 16) as u32 == EN_KILLFOCUS => {
            commit(hwnd, state);
            return 1;
        }
        PY_EVENT if l != 0 => {
            py_event(hwnd, state, *Box::from_raw(l as *mut PyEvent));
            return 1;
        }
        WM_COMMAND if (w & 0xffff) as i32 == PY_LIST && (w >> 16) as u32 == LBN_SELCHANGE => {
            let index = SendDlgItemMessageW(hwnd, PY_LIST, LB_GETCURSEL, 0, 0);
            let chosen = state
                .python
                .borrow()
                .found
                .get(index as usize)
                .map(|i| i.path.clone());
            if let Some(path) = chosen {
                let _ = python::choose(&path);
                py_buttons(hwnd, state);
                py_packages(hwnd);
            }
            return 1;
        }
        WM_COMMAND if (w >> 16) == 0 && matches!((w & 0xffff) as i32, FONT_IMPORT | FONT_DEFAULT) => {
            choose_font(hwnd, (w & 0xffff) as i32 == FONT_IMPORT);
            return 1;
        }
        WM_COMMAND if (w >> 16) == 0 && (w & 0xffff) as i32 == THEME_IMPORT => {
            import_theme(hwnd, state);
            return 1;
        }
        WM_COMMAND if (w >> 16) == 0 && (w & 0xffff) as i32 == AGENTS_OPEN => {
            // Close Settings, then open the agent dialog from the main window.
            PostMessageW(GetWindow(hwnd, GW_OWNER), WM_COMMAND, 128, 0);
            PostMessageW(hwnd, WM_COMMAND, IDCANCEL as usize, 0);
            return 1;
        }
        WM_COMMAND if (w >> 16) == 0 && (w & 0xffff) as i32 == UPDATES => {
            check_updates(hwnd);
            return 1;
        }
        WM_COMMAND if (w >> 16) == 0 && matches!((w & 0xffff) as i32, THEME_EXPORT | THEME_GUIDE_BUTTON) => {
            export_theme(hwnd, (w & 0xffff) as i32 == THEME_GUIDE_BUTTON);
            return 1;
        }
        WM_COMMAND if (w >> 16) == 0 && (w & 0xffff) as i32 == NOTE_FOLDER => {
            if let Some(folder) = crate::platform::choose_workspace(hwnd) {
                if let Ok(mut chosen) = crate::session::NEW_NOTE_FOLDER.lock() {
                    *chosen = Some(folder);
                }
                let label: Vec<u16> = note_folder_label().encode_utf16().chain([0]).collect();
                let control = GetDlgItem(hwnd, NOTE_FOLDER);
                SetWindowTextW(control, label.as_ptr());
                InvalidateRect(control, null(), 1);
            }
            return 1;
        }
        WM_COMMAND
            if (w >> 16) == 0 && (PY_LIST..PY_LIST + PY_COUNT).contains(&((w & 0xffff) as i32)) =>
        {
            py_command(hwnd, state, (w & 0xffff) as i32);
            return 1;
        }
        WM_COMMAND if (w & 0xffff) as i32 == SEED && (w >> 16) as u32 == EN_CHANGE => {
            let mut current = state.values.get();
            let mut buffer = [0u16; 24];
            let len = GetDlgItemTextW(hwnd, SEED, buffer.as_mut_ptr(), buffer.len() as i32);
            let text = String::from_utf16_lossy(&buffer[..len as usize]);
            let hex = text.trim().trim_start_matches('#');
            if hex.len() == 6
                && u32::from_str_radix(hex, 16).is_ok()
                && current.accent != accents::CUSTOM
            {
                current.accent = accents::CUSTOM;
                current.seed = u32::from_str_radix(hex, 16).ok();
                state.values.set(current);
                for index in 0..SWATCHES.len() as i32 {
                    InvalidateRect(GetDlgItem(hwnd, SWATCH + index), null(), 0);
                }
                commit(hwnd, state);
            }
        }
        WM_COMMAND if w >> 16 == 0 => {
            let id = (w & 0xffff) as i32;
            let mut current = state.values.get();
            match id {
                WORKSPACE..=1603 => current.theme = OPTIONS[(id - WORKSPACE) as usize].0,
                STUDY..=1607 => current.fullscreen = OPTIONS[(id - STUDY) as usize].0,
                TEXT_SIZE..=1753 => current.preferences.interface_size = (id - TEXT_SIZE) as u8,
                _ if (SWATCH..SWATCH + SWATCHES.len() as i32).contains(&id) => {
                    let index = (id - SWATCH) as usize;
                    let previous = current.accent;
                    current.accent = index;
                    current.preferences.imported_theme = false;
                    state.values.set(current);
                    for index in 0..SWATCHES.len() as i32 {
                        InvalidateRect(GetDlgItem(hwnd, SWATCH + index), null(), 0);
                    }
                    InvalidateRect(hwnd, null(), 0);
                    match SWATCHES[index].2 {
                        Kind::Custom => {
                            SetFocus(GetDlgItem(hwnd, SEED));
                        }
                        Kind::Cat if previous != index => meow(),
                        _ => {}
                    }
                    commit(hwnd, state);
                    position(hwnd);
                    return 1;
                }
                _ if (NAV..NAV + PAGES.len() as i32).contains(&id) => {
                    change_page(hwnd, state, (id - NAV) as usize);
                    return 1;
                }
                IDOK => {
                    // Enter presses a focused button, as Space does.
                    if crate::uia::press(GetFocus()) {
                        return 1;
                    }
                    // Enter in a field applies it, as GTK's entries do.
                    if GetFocus() == GetDlgItem(hwnd, PY_SPEC) {
                        py_command(hwnd, state, PY_ADD);
                    } else {
                        commit(hwnd, state);
                    }
                    return 1;
                }
                IDCANCEL => {
                    commit(hwnd, state);
                    EndDialog(hwnd, IDOK as isize);
                    return 1;
                }
                _ => return 0,
            }
            state.values.set(current);
            for control in (WORKSPACE..SEED).chain(TEXT_SIZE..TEXT_SIZE + 4) {
                InvalidateRect(GetDlgItem(hwnd, control), null(), 0);
            }
            commit(hwnd, state);
        }
        WM_CLOSE => {
            commit(hwnd, state);
            EndDialog(hwnd, IDOK as isize);
            return 1;
        }
        _ => return 0,
    }
    0
}

/// Post a worker's news to the Python page; dropped if it has closed.
fn py_post(dialog: usize, event: PyEvent) {
    let event = Box::into_raw(Box::new(event));
    if unsafe { PostMessageW(dialog as HWND, PY_EVENT, 0, event as isize) } == 0 {
        drop(unsafe { Box::from_raw(event) });
    }
}

/// Find every Python again, then list the chosen one's packages.
unsafe fn py_refresh(hwnd: HWND, state: &Dialog) {
    state.python.borrow_mut().status = "Looking for Python…".into();
    let dialog = hwnd as usize;
    std::thread::spawn(move || {
        let found = python::discover(None);
        let chosen = python::chosen();
        let packages = chosen.as_deref().map(python::packages).unwrap_or_default();
        py_post(dialog, PyEvent::Found(found));
        py_post(dialog, PyEvent::Packages(packages));
    });
}

unsafe fn py_packages(hwnd: HWND) {
    let dialog = hwnd as usize;
    std::thread::spawn(move || {
        let packages = python::chosen()
            .as_deref()
            .map(python::packages)
            .unwrap_or_default();
        py_post(dialog, PyEvent::Packages(packages));
    });
}

fn py_current(state: &Dialog) -> Option<python::Interpreter> {
    let chosen = python::chosen()?;
    state
        .python
        .borrow()
        .found
        .iter()
        .find(|i| i.path == chosen)
        .cloned()
}

/// Show the buttons that apply now, with their current labels.
unsafe fn py_buttons(hwnd: HWND, state: &Dialog) {
    let mut hidden = Vec::new();
    let mut show = |id, visible: bool| {
        if !visible {
            hidden.push(id);
        }
    };
    let own = python::own_root().join("env").is_dir();
    let python = state.python.borrow();
    show(PY_LIST, !python.found.is_empty());
    SetDlgItemTextW(
        hwnd,
        PY_INSTALL,
        wide(if python.installing {
            "Cancel"
        } else {
            "Install Python"
        })
        .as_ptr(),
    );
    show(PY_INSTALL, !own || python.installing);
    show(PY_REMOVE_OWN, own && !python.installing);
    drop(python);
    let current = py_current(state);
    let fix = match &current {
        Some(i) if i.managed => Some("Make a private environment"),
        Some(i) if !i.pip => Some("Add pip"),
        _ => None,
    };
    if let Some(label) = fix {
        SetDlgItemTextW(hwnd, PY_FIX, wide(label).as_ptr());
    }
    show(PY_FIX, fix.is_some());
    let usable = current.as_ref().is_some_and(|i| i.pip && !i.managed);
    for id in [PY_SPEC, PY_ADD, PY_PACKAGES, PY_UPDATE, PY_REMOVE] {
        show(id, usable);
    }
    for i in 0..python::POPULAR.len() as i32 {
        show(PY_CHIP + i, usable);
    }
    *state.hidden.borrow_mut() = hidden;
    if state.page.get() == PY_PAGE {
        position(hwnd);
    }
}

unsafe fn py_event(hwnd: HWND, state: &Dialog, event: PyEvent) {
    match event {
        PyEvent::Found(found) => {
            let list = GetDlgItem(hwnd, PY_LIST);
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            let chosen = python::chosen();
            for (index, interpreter) in found.iter().enumerate() {
                let (name, detail) = interpreter.label();
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    0,
                    wide(&format!("{name} — {detail}")).as_ptr() as isize,
                );
                if chosen.as_deref() == Some(interpreter.path.as_path()) {
                    SendMessageW(list, LB_SETCURSEL, index, 0);
                }
            }
            let mut python = state.python.borrow_mut();
            python.status = if found.is_empty() {
                "No Python found. Install it to run code blocks: a one-time 25 MB download.".into()
            } else if chosen.is_none() {
                "Choose the Python to run code blocks with.".into()
            } else if python.busy.is_none() {
                String::new()
            } else {
                python.status.clone()
            };
            python.found = found;
        }
        PyEvent::Packages(packages) => {
            let list = GetDlgItem(hwnd, PY_PACKAGES);
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for (name, version) in &packages {
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    0,
                    wide(&format!("{name}  {version}")).as_ptr() as isize,
                );
            }
            for (i, name) in python::POPULAR.iter().enumerate() {
                let have = packages
                    .iter()
                    .any(|(installed, _)| installed.eq_ignore_ascii_case(name));
                let label = if have {
                    format!("• {name}")
                } else {
                    (*name).to_owned()
                };
                SetDlgItemTextW(hwnd, PY_CHIP + i as i32, wide(&label).as_ptr());
            }
            state.python.borrow_mut().packages = packages;
        }
        PyEvent::Status(text) => state.python.borrow_mut().status = text,
        PyEvent::Done(result) => {
            {
                let mut python = state.python.borrow_mut();
                python.busy = None;
                python.installing = false;
                python.status = match result {
                    Ok(text) => text,
                    Err(text) => text,
                };
            }
            py_refresh(hwnd, state);
        }
    }
    py_buttons(hwnd, state);
    position(hwnd);
}

/// Run `job` on a worker; its progress and result come back as events.
unsafe fn py_job(
    hwnd: HWND,
    state: &Dialog,
    busy_text: String,
    job: impl FnOnce(&AtomicBool, &dyn Fn(python::Progress)) -> Result<String, String> + Send + 'static,
) {
    if state.python.borrow().busy.is_some() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut python = state.python.borrow_mut();
        python.busy = Some(cancel.clone());
        python.status = busy_text;
    }
    let dialog = hwnd as usize;
    std::thread::spawn(move || {
        let report = |progress: python::Progress| match progress {
            python::Progress::Download(fraction) => py_post(
                dialog,
                PyEvent::Status(format!("Installing Python… {}%", (fraction * 100.0) as u32)),
            ),
            python::Progress::Step(step) => py_post(dialog, PyEvent::Status(format!("{step}…"))),
            python::Progress::Line(line) => {
                let line = line.trim();
                if !line.is_empty() {
                    py_post(dialog, PyEvent::Status(line.chars().take(160).collect()));
                }
            }
        };
        let result = job(&cancel, &report);
        py_post(dialog, PyEvent::Done(result));
    });
    py_buttons(hwnd, state);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn py_install_package(hwnd: HWND, state: &Dialog, spec: String) {
    let Some(python) = python::chosen() else {
        return;
    };
    if !python::valid_spec(&spec) {
        state.python.borrow_mut().status =
            "Enter a package name, e.g. pandas or scikit-learn==1.5.".into();
        InvalidateRect(hwnd, null(), 0);
        return;
    }
    let name = spec.trim().to_owned();
    py_job(
        hwnd,
        state,
        format!("Installing {name}…"),
        move |cancel, report| {
            python::pip(&python, &["install", &name], cancel, report)
                .map(|()| format!("{name} installed."))
                .map_err(|error| format!("Couldn't install {name}. {error}"))
        },
    );
}

fn selected_package(hwnd: HWND, state: &Dialog) -> Option<String> {
    let index = unsafe { SendDlgItemMessageW(hwnd, PY_PACKAGES, LB_GETCURSEL, 0, 0) };
    state
        .python
        .borrow()
        .packages
        .get(usize::try_from(index).ok()?)
        .map(|(name, _)| name.clone())
}

unsafe fn py_command(hwnd: HWND, state: &Dialog, id: i32) {
    match id {
        PY_BROWSE => {
            let Some(path) = crate::platform::file_dialog(
                hwnd,
                false,
                "Python\0python*.exe\0All files\0*.*\0\0",
                "exe",
            ) else {
                return;
            };
            match python::probe(&path) {
                Some(_) => {
                    let _ = python::choose(&path);
                    py_refresh(hwnd, state);
                }
                None => {
                    state.python.borrow_mut().status = "That file isn't a working Python.".into()
                }
            }
        }
        PY_INSTALL => {
            let busy = state.python.borrow().busy.clone();
            if let Some(cancel) = busy {
                cancel.store(true, Ordering::Relaxed);
                return;
            }
            state.python.borrow_mut().installing = true;
            py_job(
                hwnd,
                state,
                "Installing Python… 0%".into(),
                |cancel, report| {
                    python::install_python(cancel, report)
                        .map(|_| "Python 3.13 is ready.".to_owned())
                        .map_err(|error| format!("Couldn't install Python: {error}"))
                },
            );
        }
        PY_REMOVE_OWN => {
            py_job(hwnd, state, "Removing Reze's Python…".into(), |_, _| {
                python::remove_own()
                    .map(|()| "Reze's Python was removed.".to_owned())
                    .map_err(|error| format!("Couldn't remove it: {error}"))
            });
        }
        PY_ADD => {
            let mut buffer = [0u16; 128];
            let length = GetDlgItemTextW(hwnd, PY_SPEC, buffer.as_mut_ptr(), buffer.len() as i32);
            py_install_package(
                hwnd,
                state,
                String::from_utf16_lossy(&buffer[..length as usize]),
            );
        }
        _ if (PY_CHIP..PY_CHIP + python::POPULAR.len() as i32).contains(&id) => {
            py_install_package(
                hwnd,
                state,
                python::POPULAR[(id - PY_CHIP) as usize].to_owned(),
            );
        }
        PY_UPDATE | PY_REMOVE => {
            let (Some(python), Some(name)) = (python::chosen(), selected_package(hwnd, state))
            else {
                state.python.borrow_mut().status = "Choose a package in the list first.".into();
                InvalidateRect(hwnd, null(), 0);
                return;
            };
            let update = id == PY_UPDATE;
            let busy = if update {
                format!("Updating {name}…")
            } else {
                format!("Removing {name}…")
            };
            py_job(hwnd, state, busy, move |cancel, report| {
                let args: [&str; 3] = if update {
                    ["install", "--upgrade", &name]
                } else {
                    ["uninstall", "-y", &name]
                };
                python::pip(&python, &args, cancel, report)
                    .map(|()| {
                        if update {
                            format!("{name} updated.")
                        } else {
                            format!("{name} removed.")
                        }
                    })
                    .map_err(|error| format!("Couldn't change {name}. {error}"))
            });
        }
        PY_FIX => {
            let Some(current) = py_current(state) else {
                return;
            };
            let path: PathBuf = current.path.clone();
            if current.managed {
                py_job(
                    hwnd,
                    state,
                    "Creating a private environment…".into(),
                    move |_, report| {
                        python::private_env(&path, report)
                            .map(|_| "A private environment is ready and selected.".to_owned())
                    },
                )
            } else {
                py_job(hwnd, state, "Adding pip…".into(), move |_, _| {
                    python::ensure_pip(&path).map(|()| "pip is ready.".to_owned())
                })
            }
        }
        _ => {}
    }
    InvalidateRect(hwnd, null(), 0);
}

/// Settings › Reading's sliders, as GTK's: a thick accent track, a bar
/// handle, arrows and Home/End; the value lives in the control.
const SLIDER_MOVED: usize = 0x7001;
const SLIDER_DONE: usize = 0x7002;

fn slider_range(id: i32) -> (i32, i32, i32) {
    match id {
        READING => (50, 200, 5),
        1641 => (50, 150, 1),
        1642 => (115, 220, 5),
        _ => (25, 400, 5),
    }
}

unsafe fn slider(parent: HWND, id: i32, value: i32) -> HWND {
    static CLASS: std::sync::Once = std::sync::Once::new();
    let instance = GetModuleHandleW(null());
    CLASS.call_once(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(slider_proc),
            hInstance: instance,
            lpszClassName: windows_sys::w!("RezeSettingsSlider"),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
    });
    let control = CreateWindowExW(
        0,
        windows_sys::w!("RezeSettingsSlider"),
        null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        0,
        0,
        0,
        0,
        parent,
        id as HMENU,
        instance,
        null(),
    );
    SetWindowLongPtrW(control, GWLP_USERDATA, value as isize);
    control
}

unsafe fn slider_set(hwnd: HWND, value: i32, done: bool) {
    let id = GetDlgCtrlID(hwnd);
    let (low, high, step) = slider_range(id);
    let value = (low + ((value - low) as f32 / step as f32).round() as i32 * step).clamp(low, high);
    let changed = GetWindowLongPtrW(hwnd, GWLP_USERDATA) != value as isize;
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, value as isize);
    InvalidateRect(hwnd, null(), 0);
    let parent = GetParent(hwnd);
    if changed {
        SendMessageW(parent, WM_COMMAND, (SLIDER_MOVED << 16) | id as usize, hwnd as isize);
    }
    if done {
        SendMessageW(parent, WM_COMMAND, (SLIDER_DONE << 16) | id as usize, hwnd as isize);
    }
}

unsafe fn slider_at(hwnd: HWND, x: i32) -> i32 {
    let mut area = RECT::default();
    GetClientRect(hwnd, &mut area);
    let pad = scale(hwnd, 6);
    let (low, high, _) = slider_range(GetDlgCtrlID(hwnd));
    let fraction = (x - pad) as f32 / (area.right - 2 * pad).max(1) as f32;
    low + (fraction.clamp(0.0, 1.0) * (high - low) as f32).round() as i32
}

unsafe extern "system" fn slider_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> isize {
    let x = (l & 0xffff) as i16 as i32;
    match message {
        WM_GETDLGCODE => return DLGC_WANTARROWS as isize,
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            SetCapture(hwnd);
            slider_set(hwnd, slider_at(hwnd, x), false);
            return 0;
        }
        WM_MOUSEMOVE if GetCapture() == hwnd => {
            slider_set(hwnd, slider_at(hwnd, x), false);
            return 0;
        }
        WM_LBUTTONUP if GetCapture() == hwnd => {
            ReleaseCapture();
            slider_set(hwnd, slider_at(hwnd, x), true);
            return 0;
        }
        WM_KEYDOWN => {
            let (low, high, step) = slider_range(GetDlgCtrlID(hwnd));
            let value = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as i32;
            let next = match w as u16 {
                0x25 | 0x28 => value - step,
                0x27 | 0x26 => value + step,
                0x24 => low,
                0x23 => high,
                _ => return DefWindowProcW(hwnd, message, w, l),
            };
            slider_set(hwnd, next, true);
            return 0;
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(hwnd, null(), 0);
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            if let Some(state) = (GetWindowLongPtrW(GetParent(hwnd), GWLP_USERDATA) as *const Dialog).as_ref() {
                let style = state.style.get();
                let mut area = RECT::default();
                GetClientRect(hwnd, &mut area);
                let (low, high, _) = slider_range(GetDlgCtrlID(hwnd));
                let value = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as i32;
                let pad = scale(hwnd, 6);
                let span = (area.right - 2 * pad).max(1);
                let at = pad + span * (value - low) / (high - low).max(1);
                let middle = area.bottom / 2;
                let track = scale(hwnd, 14) / 2;
                let gap = scale(hwnd, 6);
                let focus = GetFocus() == hwnd;
                let _ = state.chrome.paint(dc, area, style.card, |canvas| {
                    if at - gap > pad {
                        canvas.pill(RECT { left: pad, top: middle - track, right: at - gap, bottom: middle + track }, style.accent, None);
                    }
                    if at + gap < area.right - pad {
                        canvas.pill(
                            RECT { left: at + gap, top: middle - track, right: area.right - pad, bottom: middle + track },
                            mix(style.card, style.text, 12),
                            None,
                        );
                    }
                    let half = scale(hwnd, 2);
                    canvas.pill(
                        RECT { left: at - half, top: middle - scale(hwnd, 15), right: at + half, bottom: middle + scale(hwnd, 15) },
                        if focus { style.text } else { style.accent },
                        None,
                    );
                });
            }
            EndPaint(hwnd, &paint);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, w, l)
}

/// The choices of a pill dropdown (Images, Diagrams, Interface language).
fn choices(id: i32) -> Vec<String> {
    if id == MOTION + 4 {
        std::iter::once(crate::i18n::tr("Default").to_owned())
            .chain(crate::i18n::LANGUAGES.iter().map(|(_, native, _)| (*native).to_owned()))
            .collect()
    } else {
        LOOKS.iter().map(|title| crate::i18n::tr(title).to_owned()).collect()
    }
}

/// Open a dropdown's menu under it and keep the choice in the control.
unsafe fn choose(hwnd: HWND, state: &Dialog, id: i32) {
    let control = GetDlgItem(hwnd, id);
    let current = GetWindowLongPtrW(control, GWLP_USERDATA) as usize;
    let items: Vec<crate::menu::Item> = choices(id)
        .into_iter()
        .enumerate()
        .map(|(index, label)| {
            let mut item = crate::menu::Item::new(index + 1, label);
            item.checked = index == current;
            item
        })
        .collect();
    let mut anchor = RECT::default();
    GetWindowRect(control, &mut anchor);
    let style = state.style.get();
    let chosen = crate::menu::show(
        hwnd,
        anchor,
        &items,
        crate::menu::Style { background: style.card, selected: field_color(&style), ink: style.text, font: style.font },
    );
    if chosen > 0 {
        SetWindowLongPtrW(control, GWLP_USERDATA, (chosen - 1) as isize);
        InvalidateRect(control, null(), 0);
        commit(hwnd, state);
    }
}

/// A list row as GTK's choice rows: a tonal pill when chosen, with a check
/// on the Python list.
unsafe fn draw_list_row(state: &Dialog, item: &DRAWITEMSTRUCT) {
    let style = state.style.get();
    if item.itemID == u32::MAX {
        return;
    }
    let chosen = item.itemState & windows_sys::Win32::UI::Controls::ODS_SELECTED != 0;
    let (fill, ink) = if chosen { (style.secondary, style.on_secondary) } else { (field_color(&style), style.text) };
    let r = item.rcItem;
    let inset = RECT { left: r.left + 2, top: r.top + 2, right: r.right - 2, bottom: r.bottom - 2 };
    let _ = state.chrome.paint(item.hDC, r, field_color(&style), |canvas| {
        canvas.rounded(inset, scale(item.hwndItem, 10) as f32, fill, None);
    });
    let length = SendMessageW(item.hwndItem, LB_GETTEXTLEN, item.itemID as usize, 0).max(0) as usize;
    let mut text = vec![0u16; length + 1];
    SendMessageW(item.hwndItem, LB_GETTEXT, item.itemID as usize, text.as_mut_ptr() as isize);
    let old = SelectObject(item.hDC, style.font);
    SetBkMode(item.hDC, TRANSPARENT as i32);
    SetTextColor(item.hDC, ink);
    let mut rect = RECT { left: r.left + scale(item.hwndItem, 16), right: r.right - scale(item.hwndItem, 44), ..r };
    DrawTextW(item.hDC, text.as_ptr(), length as i32, &mut rect, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(item.hDC, old);
    if chosen && item.CtlID as i32 == PY_LIST {
        let size = scale(item.hwndItem, 20);
        state.icons.borrow_mut().draw(
            Icon::SelectAll,
            item.hDC,
            r.right - scale(item.hwndItem, 16) - size,
            (r.top + r.bottom - size) / 2,
            size,
            ink,
            fill,
        );
    }
}
