//! PDF options before export, as GTK's and Android's PDF sheet: paper,
//! margins, text size, line spacing and page numbers. Kept for next time.
use crate::picker;
use serde_json::{json, Value};
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::{DRAWITEMSTRUCT, ODS_FOCUS}, HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const PAPER: i32 = 1801;
const MARGIN: i32 = 1802;
const SIZE: i32 = 1803;
const SPACING: i32 = 1804;
const NUMBERS: i32 = 1805;
const SIZES: [(&str, &str); 11] = [
    ("a4", "A4"), ("a3", "A3"), ("a5", "A5"), ("a6", "A6"), ("iso-b4", "B4 (ISO)"),
    ("iso-b5", "B5 (ISO)"), ("iso-b6", "B6 (ISO)"), ("letter", "Letter"), ("legal", "Legal"),
    ("tabloid", "Tabloid"), ("executive", "Executive"),
];

struct State {
    options: Value,
    background: u32,
    text: u32,
    /// Export (accent) and Cancel (surface) pills, as Reze's prompts.
    pills: [(u32, u32); 2],
    brush: HBRUSH,
    canvas: Option<crate::chrome::Canvas>,
}

fn wide(text: &str) -> Vec<u16> {
    crate::i18n::tr(text).encode_utf16().chain([0]).collect()
}

/// The options to export with, or None when cancelled.
pub unsafe fn ask(owner: HWND, saved: Option<&Value>, background: u32, text: u32, accent: (u32, u32), surface: u32) -> Option<Value> {
    let mut state = State {
        options: saved.cloned().unwrap_or_else(|| json!({})),
        background,
        text,
        pills: [accent, (surface, text)],
        brush: CreateSolidBrush(background),
        canvas: crate::chrome::Canvas::new().ok(),
    };
    let result = picker::dialog(owner, crate::i18n::tr("PDF options"), (250, 196), 0, Some(proc_), (&mut state as *mut State) as isize);
    DeleteObject(state.brush);
    (result == IDOK as isize).then_some(state.options)
}

unsafe fn field(dialog: HWND, id: i32) -> String {
    let mut buffer = [0u16; 32];
    let length = GetWindowTextW(GetDlgItem(dialog, id), buffer.as_mut_ptr(), 32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

unsafe extern "system" fn proc_(dialog: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    let state = GetWindowLongPtrW(dialog, GWLP_USERDATA) as *mut State;
    match msg {
        WM_INITDIALOG => {
            SetWindowLongPtrW(dialog, GWLP_USERDATA, lparam);
            let state = &*(lparam as *const State);
            let scale = |value: i32| value * GetDpiForWindow(dialog).max(96) as i32 / 96;
            let font = crate::platform::ui_font(dialog);
            let instance = GetModuleHandleW(null());
            let add = |class: &str, title: &str, id: i32, style: u32, x: i32, y: i32, w: i32, h: i32| {
                let control = CreateWindowExW(
                    0, wide(class).as_ptr(), wide(title).as_ptr(),
                    WS_CHILD | WS_VISIBLE | style, scale(x), scale(y), scale(w), scale(h),
                    dialog, id as isize as HMENU, instance, null(),
                );
                SendMessageW(control, WM_SETFONT, font as usize, 1);
                control
            };
            let o = &state.options;
            let rows: [(&str, i32); 4] = [("Paper", PAPER), ("Margins (mm)", MARGIN), ("Text size (pt)", SIZE), ("Line spacing", SPACING)];
            for (row, (label, id)) in rows.iter().enumerate() {
                let y = 20 + row as i32 * 46;
                add("STATIC", label, -1, 0, 20, y + 6, 170, 24);
                if *id == PAPER {
                    let combo = add("COMBOBOX", "", PAPER, (CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL, 200, y, 170, 320);
                    let current = o["pageSize"].as_str().unwrap_or("a4");
                    for (index, (code, name)) in SIZES.iter().enumerate() {
                        SendMessageW(combo, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
                        if *code == current {
                            SendMessageW(combo, CB_SETCURSEL, index, 0);
                        }
                    }
                    if SendMessageW(combo, CB_GETCURSEL, 0, 0) < 0 {
                        SendMessageW(combo, CB_SETCURSEL, 0, 0);
                    }
                } else {
                    let value = match *id {
                        MARGIN => o["margin"].as_f64().unwrap_or(14.0),
                        SIZE => o["fontSize"].as_f64().unwrap_or(10.5),
                        _ => o["lineHeight"].as_f64().unwrap_or(1.5),
                    };
                    add("EDIT", &format!("{value}"), *id, WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32, 200, y, 100, 28);
                }
            }
            let numbers = add("BUTTON", "Page numbers", NUMBERS, BS_AUTOCHECKBOX as u32 | WS_TABSTOP, 20, 206, 300, 28);
            if o["pageNumbers"].as_bool().unwrap_or(true) {
                SendMessageW(numbers, BM_SETCHECK, 1, 0);
            }
            add("BUTTON", "Export PDF…", IDOK, BS_OWNERDRAW as u32 | WS_TABSTOP, 160, 256, 140, 36);
            add("BUTTON", "Cancel", IDCANCEL, BS_OWNERDRAW as u32 | WS_TABSTOP, 310, 256, 100, 36);
            1
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN if !state.is_null() => {
            let state = &*state;
            SetBkColor(wparam as HDC, state.background);
            SetTextColor(wparam as HDC, state.text);
            state.brush as isize
        }
        WM_DRAWITEM if lparam != 0 && !state.is_null() => {
            let state = &*state;
            let item = &*(lparam as *const DRAWITEMSTRUCT);
            let (fill, ink) = state.pills[usize::from(item.CtlID as i32 != IDOK)];
            if let Some(canvas) = &state.canvas {
                let _ = canvas.paint(item.hDC, item.rcItem, state.background, |canvas| {
                    canvas.pill(item.rcItem, fill, (item.itemState & ODS_FOCUS != 0).then_some(ink));
                });
            }
            let old = SelectObject(item.hDC, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT);
            SetBkMode(item.hDC, TRANSPARENT as i32);
            SetTextColor(item.hDC, ink);
            let mut label = [0u16; 32];
            let count = GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
            let mut rect = item.rcItem;
            DrawTextW(item.hDC, label.as_ptr(), count, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(item.hDC, old);
            1
        }
        WM_COMMAND => match (wparam & 0xffff) as i32 {
            IDOK if !state.is_null() => {
                let state = &mut *state;
                let number = |id: i32, low: f64, high: f64, fallback: f64| {
                    field(dialog, id).trim().replace(',', ".").parse::<f64>().map_or(fallback, |value| value.clamp(low, high))
                };
                let paper = SendMessageW(GetDlgItem(dialog, PAPER), CB_GETCURSEL, 0, 0).clamp(0, 10) as usize;
                state.options = json!({
                    "pageSize": SIZES[paper].0,
                    "margin": number(MARGIN, 4.0, 60.0, 14.0),
                    "fontSize": (number(SIZE, 5.0, 24.0, 10.5) * 2.0).round() / 2.0,
                    "lineHeight": number(SPACING, 0.9, 2.2, 1.5),
                    "pageNumbers": SendMessageW(GetDlgItem(dialog, NUMBERS), BM_GETCHECK, 0, 0) == 1,
                });
                EndDialog(dialog, IDOK as isize);
                1
            }
            IDCANCEL => {
                EndDialog(dialog, IDCANCEL as isize);
                1
            }
            _ => 0,
        },
        WM_CLOSE => {
            EndDialog(dialog, IDCANCEL as isize);
            1
        }
        _ => 0,
    }
}
