use crate::{
    accents::{self, Kind, SWATCHES},
    chrome::Canvas,
    picker,
    session::{Preferences, Reading, Theme},
};
use std::{cell::Cell, ptr::null};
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
const MOTION: i32 = 1660;
const SWATCH: i32 = 1670;
/// A swatch's side and the gap after it, in 96-DPI pixels, as GTK.
const SWATCH_SIDE: i32 = 44;
const SWATCH_STEP: i32 = 54;

const PAGES: [&str; 6] = [
    "Appearance",
    "Reading",
    "Writing",
    "Accessibility",
    "Keyboard shortcuts",
    "About",
];

const OPTIONS: [(Theme, &str); 4] = [
    (Theme::System, "System"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
    (Theme::Black, "Pure black"),
];

const METRICS: [&str; 3] = ["Text size (%)", "Reading width (%)", "Vertical spacing"];
const SWITCHES: [&str; 5] = [
    "Restore previous tabs",
    "Auto-pair brackets and quotes",
    "YouTube links as cards",
    "Follow the source caret in Split",
    "Break wide equations onto lines",
];
const SHORTCUTS: [(&str, &str); 8] = [
    ("Open note", "Ctrl+O"),
    ("Save note", "Ctrl+S"),
    ("Find in note", "Ctrl+F"),
    ("Quick switcher", "Ctrl+P"),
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
    };
    let result = picker::dialog(
        owner,
        "Settings",
        (380, 232),
        0,
        Some(proc),
        (&state as *const Dialog) as isize,
    );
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
    for i in 0..METRICS.len() as i32 {
        layout.place(READING + i, start + 240, 80 + 58 * i, 110, 38);
    }
    for i in 0..SWITCHES.len() as i32 {
        layout.place(WRITING + i, start, 76 + i * 49, available, 40);
    }
    layout.place(MOTION, start, 76, available, 40);
    layout.place(IDCANCEL, layout.width - 224, layout.height - 58, 90, 36);
    layout.place(IDOK, layout.width - 124, layout.height - 58, 96, 36);
}

unsafe fn change_page(hwnd: HWND, state: &Dialog, page: usize) {
    state.page.set(page);
    for (page_index, first, count) in [
        (0, WORKSPACE, 9),
        (0, SWATCH, SWATCHES.len() as i32),
        (1, READING, 3),
        (2, WRITING, 4),
        (3, MOTION, 1),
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
    values.preferences.reduce_motion = checked(MOTION);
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
            wide(title).as_ptr(),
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
        ])
        .enumerate()
    {
        toggle(WRITING + i as i32, title, active);
    }
    toggle(MOTION, "Reduce motion", prefs.reduce_motion);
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
            view.text(
                dc,
                &format!("{name} · {}", accents::kind_label(kind)),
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
            for (index, title) in METRICS.iter().enumerate() {
                view.text(dc, title, x, 83 + index as i32 * 58, 234);
            }
            view.text(
                dc,
                "Text follows the screen and Windows scaling; width adapts to this window.",
                x,
                258,
                width,
            );
        }
        3 => view.text(
            dc,
            "Also follows the Windows animation setting.",
            x,
            122,
            width,
        ),
        4 => {
            for (i, (label, keys)) in SHORTCUTS.iter().enumerate() {
                let y = 62 + i as i32 * 36;
                view.text(dc, label, x, y, 208);
                view.text(dc, keys, x + 212, y, 106);
            }
        }
        5 => {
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
        WM_CTLCOLOREDIT => {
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
                    index == values.accent,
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
