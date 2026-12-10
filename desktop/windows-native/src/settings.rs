use crate::python;
use crate::{
    accents::{self, Kind, SWATCHES},
    chrome::Canvas,
    picker,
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
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::*,
    },
};

const WORKSPACE: i32 = 1600;
const STUDY: i32 = 1604;
const SEED: i32 = 1608;
const NAV: i32 = 1630;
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

/// Ask GitHub off the UI thread; the answer comes back as a message box.
unsafe fn check_updates(hwnd: HWND) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static CHECKING: AtomicBool = AtomicBool::new(false);
    if CHECKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let button = GetDlgItem(hwnd, UPDATES);
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    SetWindowTextW(button, wide("Checking…").as_ptr());
    windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(button, 0);
    let (owner, button) = (hwnd as usize, button as usize);
    std::thread::spawn(move || {
        let answer = crate::update::fetch().and_then(|list| crate::update::newer(&list, env!("CARGO_PKG_VERSION")));
        let (owner, button) = (owner as HWND, button as HWND);
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // Settings may have closed meanwhile; then the answer has no owner.
        let owner = if IsWindow(owner) != 0 { owner } else { std::ptr::null_mut() };
        if IsWindow(button) != 0 {
            SetWindowTextW(button, wide("Check for updates…").as_ptr());
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(button, 1);
        }
        match answer {
            Ok(Some((latest, page))) => {
                let text = wide(&format!("Reze {latest} is available (you have {}).\n\nOpen its download page?", env!("CARGO_PKG_VERSION")));
                if MessageBoxW(owner, text.as_ptr(), windows_sys::w!("Reze"), MB_YESNO | MB_ICONINFORMATION) == IDYES {
                    let page = wide(if page.starts_with("https://github.com/") { &page } else { "https://github.com/YashMahawa/reze/releases" });
                    windows_sys::Win32::UI::Shell::ShellExecuteW(owner, windows_sys::w!("open"), page.as_ptr(), null(), null(), SW_SHOWNORMAL);
                }
            }
            Ok(None) => {
                let text = wide(&format!("You have the latest version ({}).", env!("CARGO_PKG_VERSION")));
                MessageBoxW(owner, text.as_ptr(), windows_sys::w!("Reze"), MB_OK | MB_ICONINFORMATION);
            }
            Err(reason) => {
                let text = wide(&reason);
                MessageBoxW(owner, text.as_ptr(), windows_sys::w!("Reze"), MB_OK | MB_ICONWARNING);
            }
        }
        CHECKING.store(false, Ordering::SeqCst);
    });
}

unsafe fn choose_font(hwnd: HWND, import: bool) {
    let say = |text: &str| {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        MessageBoxW(hwnd, wide.as_ptr(), windows_sys::w!("Reze"), MB_OK);
    };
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
    let say = |text: &str| {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        MessageBoxW(hwnd, wide.as_ptr(), windows_sys::w!("Reze"), MB_OK);
    };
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
    let wide: Vec<u16> = message.encode_utf16().chain([0]).collect();
    MessageBoxW(hwnd, wide.as_ptr(), windows_sys::w!("Reze"), MB_OK);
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
const PY_PAGE: usize = 4;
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

const PAGES: [&str; 8] = [
    "Appearance",
    "Reading",
    "Writing",
    "Accessibility",
    "Python",
    "Keyboard shortcuts",
    "About",
    "AI agents",
];

const OPTIONS: [(Theme, &str); 4] = [
    (Theme::System, "System"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
    (Theme::Black, "Pure black"),
];

const METRICS: [&str; 3] = ["Text size (%)", "Reading width (%)", "Vertical spacing"];
/// Images and Diagrams appearance, GTK's choices in media.rs code order.
const LOOKS: [&str; 5] = ["Original", "Invert in dark themes", "Auto adapt to theme", "Theme monochrome", "Separate from theme"];
const LOOK_TITLES: [&str; 2] = ["Images", "Diagrams"];
const LOOK: i32 = READING + 3;
const TOUCHPAD: i32 = READING + 5;
const SWITCHES: [&str; 12] = [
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
];
const SHORTCUTS: [(&str, &str); 10] = [
    ("Open note", "Ctrl+O"),
    ("Save note", "Ctrl+S"),
    ("Find in note", "Ctrl+F"),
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
    style: Style,
    chrome: Canvas,
    background: HBRUSH,
    entry: HBRUSH,
    page: Cell<usize>,
    invalid: Cell<Option<usize>>,
    python: RefCell<PyPage>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.background);
            DeleteObject(self.entry);
        }
    }
}

pub unsafe fn open(owner: HWND, values: Values, style: Style) -> Option<Values> {
    let state = Dialog {
        values: Cell::new(values),
        background: CreateSolidBrush(style.background),
        entry: CreateSolidBrush(style.card),
        style,
        chrome: Canvas::default(),
        page: Cell::new(0),
        invalid: Cell::new(None),
        python: RefCell::new(PyPage::default()),
    };
    let result = picker::dialog(
        owner,
        "Settings",
        (380, 232),
        0,
        Some(proc),
        (&state as *const Dialog) as isize,
    );
    if let Some(busy) = &state.python.borrow().busy {
        busy.store(true, Ordering::Relaxed);
    }
    (result == IDOK as isize).then(|| state.values.get())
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

    unsafe fn wrapped(&self, dc: HDC, text: &str, x: i32, y: i32, width: i32) {
        let mut rect = RECT {
            left: scale(self.dialog, x),
            top: scale(self.dialog, y),
            right: scale(self.dialog, x + width),
            bottom: scale(self.dialog, y + 64),
        };
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut rect,
            DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }

    unsafe fn text(&self, dc: HDC, text: &str, x: i32, y: i32, width: i32) {
        let text = crate::i18n::tr(text);
        let mut rect = RECT {
            left: scale(self.dialog, x),
            top: scale(self.dialog, y),
            right: scale(self.dialog, x + width),
            bottom: scale(self.dialog, y + 32),
        };
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut rect,
            DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
}

unsafe fn position(hwnd: HWND) {
    let layout = Layout::new(hwnd);
    for i in 0..PAGES.len() as i32 {
        layout.place(NAV + i, 24, 64 + i * 43, 196, 38);
    }
    let start = 250;
    let available = layout.width - start - 32;
    let span = (available / 4).max(25);
    for row in 0..2 {
        for option in 0..4 {
            layout.place(
                WORKSPACE + row * 4 + option,
                start + option * span,
                108 + row * 77,
                span - 5,
                36,
            );
        }
    }
    let (per_row, rows) = swatch_grid(available);
    for index in 0..SWATCHES.len() as i32 {
        layout.place(
            SWATCH + index,
            start + (index % per_row) * SWATCH_STEP,
            272 + (index / per_row) * SWATCH_STEP,
            SWATCH_SIDE,
            SWATCH_SIDE,
        );
    }
    layout.place(SEED, start, 272 + rows * SWATCH_STEP + 34, 184, 36);
    let below = 272 + rows * SWATCH_STEP + 34 + 132;
    layout.place(THEME_EXPORT, start, below, 236, 38);
    layout.place(UPDATES, start, 250, 236, 38);
    layout.place(AGENTS_OPEN, start, 176, 236, 38);
    layout.place(THEME_GUIDE_BUTTON, start + 248, below, 236, 38);
    layout.place(THEME_IMPORT, start + 496, below, 180, 38);
    for i in 0..METRICS.len() as i32 {
        layout.place(READING + i, start + 240, 80 + 58 * i, 110, 38);
    }
    for i in 0..LOOK_TITLES.len() as i32 {
        layout.place(LOOK + i, start + 240, 80 + 58 * (3 + i), 260, 220);
    }
    layout.place(TOUCHPAD, start + 240, 80 + 58 * 5, 110, 38);
    layout.place(FONT_IMPORT, start, 482, 200, 38);
    layout.place(FONT_DEFAULT, start + 212, 482, 200, 38);
    for i in 0..SWITCHES.len() as i32 {
        // Two columns so every switch fits above the dialog's buttons.
        let half = (SWITCHES.len() as i32 + 1) / 2;
        let column = (available - 16) / 2;
        layout.place(
            WRITING + i,
            start + (i / half) * (column + 16),
            76 + (i % half) * 44,
            column,
            38,
        );
    }
    let rows = (SWITCHES.len() as i32 + 1) / 2;
    layout.place(NOTE_FOLDER, start, 76 + rows * 44 + 12, available.min(460), 38);
    layout.place(MOTION, start, 76, available, 40);
    layout.place(MOTION + 1, start, 125, available, 40);
    layout.place(MOTION + 3, start, 174, available, 40);
    layout.place(MOTION + 2, start + 240, 231, 200, 200);
    layout.place(MOTION + 4, start + 240, 285, 260, 320);
    layout.place(PY_LIST, start, 118, available, 128);
    layout.place(PY_BROWSE, start, 254, 214, 38);
    layout.place(PY_INSTALL, start + 222, 254, 170, 38);
    layout.place(PY_REMOVE_OWN, start + 400, 254, 214, 38);
    layout.place(PY_SPEC, start, 362, (available - 132).max(120), 36);
    layout.place(PY_ADD, start + (available - 120).max(130), 361, 120, 38);
    let chip = ((available - 5 * 8) / 6).clamp(60, 112);
    for i in 0..python::POPULAR.len() as i32 {
        layout.place(PY_CHIP + i, start + i * (chip + 8), 410, chip, 36);
    }
    layout.place(
        PY_PACKAGES,
        start,
        456,
        available,
        (layout.height - 456 - 120).max(60),
    );
    layout.place(PY_UPDATE, start, layout.height - 108, 100, 36);
    layout.place(PY_REMOVE, start + 108, layout.height - 108, 100, 36);
    layout.place(PY_FIX, start + 216, layout.height - 108, 240, 36);
    layout.place(IDCANCEL, layout.width - 224, layout.height - 58, 90, 36);
    layout.place(IDOK, layout.width - 124, layout.height - 58, 96, 36);
}

unsafe fn change_page(hwnd: HWND, state: &Dialog, page: usize) {
    state.page.set(page);
    for (page_index, first, count) in [
        (0, WORKSPACE, 9),
        (0, SWATCH, SWATCHES.len() as i32),
        (1, READING, 6),
        (2, WRITING, SWITCHES.len() as i32),
        (3, MOTION, 5),
        (2, NOTE_FOLDER, 1),
        (0, THEME_EXPORT, 2),
        (0, THEME_IMPORT, 1),
        (1, FONT_IMPORT, 2),
        (6, UPDATES, 1),
        (7, AGENTS_OPEN, 1),
        (PY_PAGE, PY_LIST, PY_COUNT),
    ] {
        let show = if page_index == page {
            SW_SHOWNA
        } else {
            SW_HIDE
        };
        for id in first..first + count {
            ShowWindow(GetDlgItem(hwnd, id), show);
        }
    }
    for i in 0..PAGES.len() as i32 {
        InvalidateRect(GetDlgItem(hwnd, NAV + i), null(), 0);
    }
    if page == PY_PAGE {
        py_buttons(hwnd, state);
        if state.python.borrow().found.is_empty() && state.python.borrow().busy.is_none() {
            py_refresh(hwnd, state);
        }
    }
    InvalidateRect(hwnd, null(), 0);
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
    values.reading = Reading {
        size: values.reading.size,
        text: text(READING)
            .trim()
            .trim_end_matches('%')
            .parse::<u32>()
            .ok()
            .filter(|percent| (50..=200).contains(percent))
            .ok_or((1, READING))?,
        width: text(READING + 1)
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|width| (50..=150).contains(width))
            .ok_or((1, READING + 1))?,
        leading: text(READING + 2)
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| (1.15..=2.2).contains(value))
            .ok_or((1, READING + 2))?,
    };
    let checked = |id| SendMessageW(GetDlgItem(hwnd, id), BM_GETCHECK, 0, 0) != 0;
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
    let choice = |id| SendMessageW(GetDlgItem(hwnd, id), CB_GETCURSEL, 0, 0).clamp(0, LOOKS.len() as isize - 1) as u8;
    values.preferences.image_appearance = choice(LOOK);
    values.preferences.touchpad_speed = text(TOUCHPAD)
        .trim()
        .trim_end_matches('%')
        .parse::<u32>()
        .ok()
        .filter(|speed| (25..=400).contains(speed))
        .ok_or((1, TOUCHPAD))?;
    values.preferences.svg_appearance = choice(LOOK + 1);
    values.preferences.reduce_motion = checked(MOTION);
    values.preferences.strong_focus = checked(MOTION + 1);
    values.preferences.expressive_motion = checked(MOTION + 3);
    values.preferences.language = SendMessageW(GetDlgItem(hwnd, MOTION + 4), CB_GETCURSEL, 0, 0)
        .clamp(0, crate::i18n::LANGUAGES.len() as isize) as u8;
    values.preferences.interface_size = SendMessageW(GetDlgItem(hwnd, MOTION + 2), CB_GETCURSEL, 0, 0).clamp(0, 3) as u8;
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
    let width = scale(hwnd, 1040)
        .min(work.right - work.left - 20)
        .max(scale(hwnd, 600));
    let height = scale(hwnd, 720).min((work.bottom - work.top - 20).max(1));
    SetWindowPos(
        hwnd,
        std::ptr::null_mut(),
        work.left + (work.right - work.left - width) / 2,
        work.top + (work.bottom - work.top - height) / 2,
        width,
        height,
        SWP_NOZORDER,
    );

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
        SendMessageW(control, WM_SETFONT, state.style.font as usize, 1);
        control
    };
    let button = |id, name| add(id, windows_sys::w!("BUTTON"), name, BS_OWNERDRAW as u32);
    for (index, label) in PAGES.iter().enumerate() {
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
    for (i, text) in [
        current.reading.text.to_string(),
        current.reading.width.to_string(),
        format!("{:.2}", current.reading.leading),
    ]
    .iter()
    .enumerate()
    {
        let field = add(
            READING + i as i32,
            windows_sys::w!("EDIT"),
            text,
            ES_AUTOHSCROLL as u32,
        );
        SendMessageW(field, EM_LIMITTEXT, 6, 0);
    }
    let toggle = |id, title, active| {
        let control = add(id, windows_sys::w!("BUTTON"), title, BS_AUTOCHECKBOX as u32);
        SendMessageW(control, BM_SETCHECK, usize::from(active), 0);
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
        ])
        .enumerate()
    {
        toggle(WRITING + i as i32, title, active);
    }
    toggle(MOTION, "Reduce motion", prefs.reduce_motion);
    toggle(MOTION + 1, "Strong focus rings", prefs.strong_focus);
    toggle(MOTION + 3, "Expressive motion", prefs.expressive_motion);
    let languages = add(MOTION + 4, windows_sys::w!("COMBOBOX"), "", (CBS_DROPDOWNLIST | WS_VSCROLL as i32) as u32);
    for title in std::iter::once("Default").chain(crate::i18n::LANGUAGES.iter().map(|(_, native, _)| *native)) {
        let wide: Vec<u16> = crate::i18n::tr(title).encode_utf16().chain([0]).collect();
        SendMessageW(languages, CB_ADDSTRING, 0, wide.as_ptr() as isize);
    }
    SendMessageW(languages, CB_SETCURSEL, usize::from(prefs.language), 0);
    let sizes = add(MOTION + 2, windows_sys::w!("COMBOBOX"), "", (CBS_DROPDOWNLIST | WS_VSCROLL as i32) as u32);
    for title in ["Default", "Large", "Larger", "Largest"] {
        let wide: Vec<u16> = crate::i18n::tr(title).encode_utf16().chain([0]).collect();
        SendMessageW(sizes, CB_ADDSTRING, 0, wide.as_ptr() as isize);
    }
    SendMessageW(sizes, CB_SETCURSEL, usize::from(prefs.interface_size.min(3)), 0);
    let speed = add(TOUCHPAD, windows_sys::w!("EDIT"), &prefs.touchpad_speed.to_string(), ES_AUTOHSCROLL as u32);
    SendMessageW(speed, EM_LIMITTEXT, 4, 0);
    for (i, value) in [prefs.image_appearance, prefs.svg_appearance].into_iter().enumerate() {
        let combo = add(LOOK + i as i32, windows_sys::w!("COMBOBOX"), "", (CBS_DROPDOWNLIST | WS_VSCROLL as i32) as u32);
        for title in LOOKS {
            let wide: Vec<u16> = crate::i18n::tr(title).encode_utf16().chain([0]).collect();
            SendMessageW(combo, CB_ADDSTRING, 0, wide.as_ptr() as isize);
        }
        SendMessageW(combo, CB_SETCURSEL, usize::from(value.min(4)), 0);
    }
    let list_style = (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32 | WS_VSCROLL | WS_BORDER;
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
    button(IDOK, "Apply");
    button(IDCANCEL, "Cancel");
    position(hwnd);
    change_page(hwnd, state, 0);
    SetFocus(GetDlgItem(hwnd, NAV));
}

unsafe fn paint(hwnd: HWND, state: &Dialog) {
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut area = RECT::default();
    GetClientRect(hwnd, &mut area);
    FillRect(dc, &area, state.background);
    let old = SelectObject(dc, state.style.font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, state.style.accent);
    let view = Layout::new(hwnd);
    let x = 250;
    let width = view.width - x - 30;
    let page = state.page.get();
    view.text(dc, "Settings", 26, 24, 190);
    view.text(dc, PAGES[page], x, 25, width);
    SetTextColor(dc, state.style.text);
    match page {
        0 => {
            view.text(dc, "System follows your desktop colors.", x, 54, width);
            view.text(dc, "Workspace theme", x, 78, width);
            view.text(dc, "Fullscreen theme", x, 155, width);
            view.text(dc, "Theme color", x, 236, width);
            let (_, rows) = swatch_grid(width + 2);
            let caption_y = 272 + rows * SWATCH_STEP - 6;
            let (_, name, kind) = SWATCHES[state.values.get().accent];
            let imported = state
                .values
                .get()
                .preferences
                .imported_theme
                .then(accents::imported_name)
                .flatten();
            view.text(
                dc,
                &imported.map_or_else(
                    || format!("{name} · {}", accents::kind_label(kind)),
                    |theme| format!("{theme} · Imported theme"),
                ),
                x,
                caption_y,
                width,
            );
            view.text(
                dc,
                "Custom color: #RRGGBB",
                x + 196,
                caption_y + 36,
                width - 196,
            );
            view.wrapped(
                dc,
                "System uses your desktop accent when available; otherwise Reze red. Multicolor palettes also tint the paper and add a quiet background pattern.",
                x,
                caption_y + 82,
                width,
            );
        }
        1 => {
            for (index, title) in METRICS.iter().chain(LOOK_TITLES.iter()).chain(["Touchpad scroll speed (%)"].iter()).enumerate() {
                view.text(dc, title, x, 83 + index as i32 * 58, 234);
            }
            view.text(
                dc,
                "Text follows the screen and Windows scaling; width adapts to this window. Auto recolours pictures and diagrams to the theme.",
                x,
                432,
                width,
            );
        }
        3 => {
            view.text(dc, "Interface text size", x, 234, 234);
            view.text(dc, "Interface language", x, 288, 234);
            view.text(
                dc,
                "Reduce motion also follows Windows animations. Interface text size applies on restart.",
                x,
                340,
                width,
            );
        }
        PY_PAGE => {
            view.text(
                dc,
                "Run Python code blocks in your notes. Reze uses a Python you already have, or installs one only if you ask.",
                x,
                52,
                width,
            );
            SetTextColor(dc, state.style.accent);
            view.text(dc, "Python to use", x, 86, width);
            let packages = state.python.borrow().packages.len();
            view.text(dc, "Packages", x, 330, width);
            view.text(
                dc,
                &format!("Installed ({packages})"),
                x + width / 2,
                330,
                width / 2,
            );
            SetTextColor(dc, state.style.text);
            view.text(dc, &state.python.borrow().status, x, 296, width);
        }
        5 => {
            for (i, (label, keys)) in SHORTCUTS.iter().enumerate() {
                let y = 62 + i as i32 * 36;
                view.text(dc, label, x, y, 208);
                view.text(dc, keys, x + 212, y, 106);
            }
        }
        7 => {
            view.text(
                dc,
                "Agents such as Claude connect to Reze over MCP, locally or through a cloud link.",
                x,
                80,
                width,
            );
            view.text(
                dc,
                "Live Agent Access lets a connected agent list, read and edit your open tabs while Reze runs.",
                x,
                128,
                width,
            );
        }
        6 => {
            let mark = if state.style.dark {
                include_str!("../reze-mark-dark.svg")
            } else {
                include_str!("../reze-mark.svg")
            };
            let side = scale(hwnd, 72);
            let rect = RECT {
                left: scale(hwnd, x) - side / 8,
                top: scale(hwnd, 60),
                right: scale(hwnd, x) - side / 8 + side,
                bottom: scale(hwnd, 60) + side,
            };
            let _ = state
                .chrome
                .paint(dc, rect, state.style.background, |canvas| {
                    canvas.svg(rect, mark)
                });
            view.text(
                dc,
                concat!("Reze ", env!("CARGO_PKG_VERSION")),
                x,
                140,
                width,
            );
            view.text(
                dc,
                "Formerly Super MD. Your notes and settings carry over.",
                x,
                170,
                width,
            );
            view.text(
                dc,
                "Check for updates asks GitHub for the newest release; nothing is downloaded until you choose to.",
                x,
                212,
                width,
            );
        }
        _ => {}
    }
    if state.invalid.get() == Some(page) {
        let error = if page == 0 {
            "Enter a six-digit hex color."
        } else {
            "Use 50–200% text, 50–150% width and 1.15–2.20 spacing."
        };
        SetTextColor(dc, state.style.accent);
        view.text(dc, error, x, view.height - 96, width);
    }
    SelectObject(dc, old);
    EndPaint(hwnd, &paint);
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
    let style = &state.style;
    match message {
        WM_SIZE => position(hwnd),
        WM_ERASEBKGND => return 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLORDLG | WM_CTLCOLORBTN => {
            SetTextColor(w as HDC, style.text);
            SetBkColor(w as HDC, style.background);
            return state.background as isize;
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            SetTextColor(w as HDC, style.text);
            SetBkColor(w as HDC, style.card);
            return state.entry as isize;
        }
        WM_PAINT => paint(hwnd, state),
        WM_DRAWITEM if l != 0 => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let id = item.CtlID as i32;
            let values = state.values.get();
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
                if item.itemState & ODS_FOCUS != 0 {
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
                    .paint(item.hDC, item.rcItem, style.background, |canvas| {
                        canvas.svg(item.rcItem, &svg);
                    });
                return 1;
            }
            let navigation = (NAV..NAV + PAGES.len() as i32).contains(&id);
            let selected = match id {
                WORKSPACE..=1603 => OPTIONS[(id - WORKSPACE) as usize].0 == values.theme,
                STUDY..=1607 => OPTIONS[(id - STUDY) as usize].0 == values.fullscreen,
                IDOK => true,
                _ => navigation && (id - NAV) as usize == state.page.get(),
            };
            let fill = if id == IDOK {
                style.accent
            } else if selected {
                style.secondary
            } else if navigation {
                style.background
            } else {
                style.card
            };
            let text = if id == IDOK {
                style.on_accent
            } else if selected {
                style.on_secondary
            } else {
                style.text
            };
            let _ = state
                .chrome
                .paint(item.hDC, item.rcItem, style.background, |canvas| {
                    canvas.pill(
                        item.rcItem,
                        fill,
                        (item.itemState & ODS_FOCUS != 0).then_some(text),
                    );
                });
            let previous = SelectObject(item.hDC, style.font);
            SetBkMode(item.hDC, TRANSPARENT as i32);
            SetTextColor(item.hDC, text);
            let mut caption = [0u16; 64];
            let count = GetWindowTextW(item.hwndItem, caption.as_mut_ptr(), caption.len() as i32);
            let mut rect = item.rcItem;
            let align = if navigation {
                rect.left += scale(hwnd, 16);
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
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_COMMAND if w >> 16 == 0 => {
            let id = (w & 0xffff) as i32;
            let mut current = state.values.get();
            match id {
                WORKSPACE..=1603 => current.theme = OPTIONS[(id - WORKSPACE) as usize].0,
                STUDY..=1607 => current.fullscreen = OPTIONS[(id - STUDY) as usize].0,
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
                    return 1;
                }
                _ if (NAV..NAV + PAGES.len() as i32).contains(&id) => {
                    change_page(hwnd, state, (id - NAV) as usize);
                    return 1;
                }
                IDOK => {
                    match values(hwnd, current) {
                        Ok(new_values) => {
                            state.values.set(new_values);
                            EndDialog(hwnd, IDOK as isize);
                        }
                        Err((page, field)) => {
                            state.invalid.set(Some(page));
                            change_page(hwnd, state, page);
                            SetFocus(GetDlgItem(hwnd, field));
                        }
                    }
                    return 1;
                }
                IDCANCEL => {
                    EndDialog(hwnd, 0);
                    return 1;
                }
                _ => return 0,
            }
            state.values.set(current);
            for control in WORKSPACE..SEED {
                InvalidateRect(GetDlgItem(hwnd, control), null(), 0);
            }
        }
        WM_CLOSE => {
            EndDialog(hwnd, 0);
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
    let page = state.page.get() == PY_PAGE;
    let show = |id, visible: bool| {
        ShowWindow(
            GetDlgItem(hwnd, id),
            if page && visible { SW_SHOWNA } else { SW_HIDE },
        );
    };
    let own = python::own_root().join("env").is_dir();
    let python = state.python.borrow();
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
    InvalidateRect(hwnd, null(), 0);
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
