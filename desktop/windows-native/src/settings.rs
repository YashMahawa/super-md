use crate::{chrome::Canvas, picker, session::Theme};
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

#[derive(Clone, Copy)]
pub struct Appearance {
    pub theme: Theme,
    pub fullscreen: Theme,
    pub seed: Option<u32>,
}

pub struct Style {
    pub background: u32,
    pub card: u32,
    pub text: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub font: HFONT,
}

struct Dialog {
    appearance: Cell<Appearance>,
    style: Style,
    chrome: Option<Canvas>,
    entry: HBRUSH,
    invalid: Cell<bool>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.entry);
        }
    }
}

const OPTIONS: [(Theme, &str); 4] = [
    (Theme::System, "System"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
    (Theme::Black, "Pure black"),
];

pub unsafe fn open(owner: HWND, appearance: Appearance, style: Style) -> Option<Appearance> {
    let state = Dialog {
        appearance: Cell::new(appearance),
        entry: CreateSolidBrush(style.card),
        style,
        chrome: Canvas::new().ok(),
        invalid: Cell::new(false),
    };
    let result = picker::dialog(
        owner,
        "Settings",
        (380, 232),
        0,
        Some(proc),
        (&state as *const Dialog) as isize,
    );
    (result == IDOK as isize).then(|| state.appearance.get())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn scale(hwnd: HWND, value: i32) -> i32 {
    value * GetDpiForWindow(hwnd).max(96) as i32 / 96
}

unsafe fn position(hwnd: HWND) {
    let mut area = RECT::default();
    GetClientRect(hwnd, &mut area);
    let x = scale(hwnd, 170);
    let span = (area.right - x - scale(hwnd, 24)).max(4) / 4;
    let place = |id, px, y, w, h| {
        MoveWindow(
            GetDlgItem(hwnd, id),
            px,
            scale(hwnd, y),
            w,
            scale(hwnd, h),
            1,
        )
    };
    for row in 0..2 {
        for option in 0..4 {
            place(
                WORKSPACE + row * 4 + option,
                x + option * span,
                88 + row * 72,
                (span - scale(hwnd, 4)).max(1),
                33,
            );
        }
    }
    place(SEED, x, 237, (span * 2).max(60), 32);
    place(
        IDCANCEL,
        (area.right - scale(hwnd, 218)).max(0),
        305,
        scale(hwnd, 90),
        36,
    );
    place(
        IDOK,
        (area.right - scale(hwnd, 120)).max(0),
        305,
        scale(hwnd, 96),
        36,
    );
}

unsafe fn caption(hwnd: HWND, dc: HDC, text: &str, x: i32, y: i32, width: i32, height: i32) {
    let mut rect = RECT {
        left: scale(hwnd, x),
        top: scale(hwnd, y),
        right: scale(hwnd, x + width),
        bottom: scale(hwnd, y + height),
    };
    DrawTextW(
        dc,
        wide(text).as_ptr(),
        -1,
        &mut rect,
        DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
}

unsafe extern "system" fn proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> isize {
    if message == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
        let state = &*(l as *const Dialog);
        let mut size = RECT {
            left: 0,
            top: 0,
            right: scale(hwnd, 700),
            bottom: scale(hwnd, 365),
        };
        AdjustWindowRectEx(
            &mut size,
            GetWindowLongW(hwnd, GWL_STYLE) as u32,
            0,
            GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
        );
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            size.right - size.left,
            size.bottom - size.top,
            SWP_NOMOVE | SWP_NOZORDER,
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
        for (index, (_, label)) in OPTIONS.iter().enumerate() {
            for group in [WORKSPACE, STUDY] {
                add(
                    group + index as i32,
                    windows_sys::w!("BUTTON"),
                    label,
                    BS_OWNERDRAW as u32,
                );
            }
        }
        let seed = state
            .appearance
            .get()
            .seed
            .map_or_else(String::new, |value| format!("#{value:06X}"));
        let field = add(SEED, windows_sys::w!("EDIT"), &seed, ES_AUTOHSCROLL as u32);
        SendMessageW(field, EM_LIMITTEXT, 7, 0);
        SendMessageW(field, 0x1501, 0, windows_sys::w!("Default") as isize);
        add(
            IDOK,
            windows_sys::w!("BUTTON"),
            "Apply",
            BS_OWNERDRAW as u32,
        );
        add(
            IDCANCEL,
            windows_sys::w!("BUTTON"),
            "Cancel",
            BS_OWNERDRAW as u32,
        );
        position(hwnd);
        SetFocus(GetDlgItem(hwnd, WORKSPACE));
        return 0;
    }
    let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog).as_ref() else {
        return 0;
    };
    let style = &state.style;
    match message {
        WM_SIZE => position(hwnd),
        WM_ERASEBKGND => return 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT if l as HWND == GetDlgItem(hwnd, SEED) => {
            SetTextColor(w as HDC, style.text);
            SetBkColor(w as HDC, style.card);
            return state.entry as isize;
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut area = RECT::default();
            GetClientRect(hwnd, &mut area);
            let brush = CreateSolidBrush(style.background);
            FillRect(dc, &area, brush);
            DeleteObject(brush);
            let rail = RECT {
                right: scale(hwnd, 145),
                ..area
            };
            FillRect(dc, &rail, state.entry);
            let old = SelectObject(dc, style.font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, style.accent);
            caption(hwnd, dc, "Appearance", 24, 22, 125, 34);
            SetTextColor(dc, style.text);
            caption(
                hwnd,
                dc,
                "System follows your desktop colours.",
                170,
                20,
                470,
                34,
            );
            caption(hwnd, dc, "Workspace theme", 170, 58, 470, 30);
            caption(hwnd, dc, "Fullscreen theme", 170, 130, 470, 30);
            caption(hwnd, dc, "Theme colour", 170, 202, 470, 30);
            let hint = if state.invalid.get() {
                "Enter a six-digit hex colour."
            } else {
                "Use #RRGGBB, or leave blank for the default."
            };
            caption(hwnd, dc, hint, 170, 271, 470, 26);
            SelectObject(dc, old);
            EndPaint(hwnd, &paint);
        }
        WM_DRAWITEM if l != 0 => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let id = item.CtlID as i32;
            let appearance = state.appearance.get();
            let selected = match id {
                WORKSPACE..=1603 => OPTIONS[(id - WORKSPACE) as usize].0 == appearance.theme,
                STUDY..=1607 => OPTIONS[(id - STUDY) as usize].0 == appearance.fullscreen,
                IDOK => true,
                _ => false,
            };
            let fill = if selected { style.accent } else { style.card };
            let text = if selected {
                style.on_accent
            } else {
                style.text
            };
            if let Some(canvas) = &state.chrome {
                let _ = canvas.paint(item.hDC, item.rcItem, style.background, |canvas| {
                    canvas.pill(
                        item.rcItem,
                        fill,
                        (item.itemState & ODS_FOCUS != 0).then_some(text),
                    );
                });
            }
            let previous = SelectObject(item.hDC, style.font);
            SetBkMode(item.hDC, TRANSPARENT as i32);
            SetTextColor(item.hDC, text);
            let mut caption = [0u16; 48];
            let count = GetWindowTextW(item.hwndItem, caption.as_mut_ptr(), caption.len() as i32);
            let mut rect = item.rcItem;
            DrawTextW(
                item.hDC,
                caption.as_ptr(),
                count,
                &mut rect,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            SelectObject(item.hDC, previous);
            return 1;
        }
        WM_COMMAND => {
            let id = (w & 0xffff) as i32;
            let mut value = state.appearance.get();
            match id {
                WORKSPACE..=1603 => value.theme = OPTIONS[(id - WORKSPACE) as usize].0,
                STUDY..=1607 => value.fullscreen = OPTIONS[(id - STUDY) as usize].0,
                IDOK => {
                    let mut buffer = [0u16; 8];
                    let len = GetDlgItemTextW(hwnd, SEED, buffer.as_mut_ptr(), buffer.len() as i32)
                        as usize;
                    let entry = String::from_utf16_lossy(&buffer[..len]);
                    if entry.is_empty() {
                        value.seed = None;
                    } else {
                        let hex = entry.strip_prefix('#').unwrap_or(&entry);
                        if let Some(rgb) = (hex.len() == 6)
                            .then(|| u32::from_str_radix(hex, 16).ok())
                            .flatten()
                        {
                            value.seed = Some(rgb);
                        } else {
                            state.invalid.set(true);
                            InvalidateRect(hwnd, null(), 0);
                            return 1;
                        }
                    }
                    state.appearance.set(value);
                    EndDialog(hwnd, IDOK as isize);
                    return 1;
                }
                IDCANCEL => {
                    EndDialog(hwnd, 0);
                    return 1;
                }
                _ => return 0,
            }
            state.appearance.set(value);
            for control in WORKSPACE..SEED {
                InvalidateRect(GetDlgItem(hwnd, control), null(), 0);
            }
        }
        WM_CLOSE => {
            EndDialog(hwnd, 0);
        }
        _ => return 0,
    }
    1
}
