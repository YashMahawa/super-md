use crate::{chrome::Canvas, picker};
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_FOCUS},
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::*,
    },
};

const BODY: i32 = 1701;

pub struct Style {
    pub background: u32,
    pub surface: u32,
    pub text: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub font: HFONT,
}

struct Prompt<'a> {
    message: &'a str,
    confirm: bool,
    style: Style,
    brush: HBRUSH,
    canvas: Option<Canvas>,
}

impl Drop for Prompt<'_> {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.brush);
        }
    }
}

pub unsafe fn show(owner: HWND, message: &str, confirm: bool, style: Style) -> i32 {
    let model = Prompt {
        message,
        confirm,
        brush: CreateSolidBrush(style.background),
        style,
        canvas: Canvas::new().ok(),
    };
    let result = picker::dialog(
        owner,
        "Super MD",
        (320, 135),
        0,
        Some(proc),
        (&model as *const Prompt<'_>) as isize,
    );
    if result > 0 {
        result as i32
    } else if confirm {
        IDNO
    } else {
        IDOK
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
        let model = &*(l as *const Prompt<'_>);
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client);
        let scale = |value| value * GetDpiForWindow(hwnd).max(96) as i32 / 96;
        let instance = GetModuleHandleW(null());
        let text = wide(&model.message.replace("\r\n", "\n").replace('\n', "\r\n"));
        let font = if model.style.font.is_null() {
            GetStockObject(DEFAULT_GUI_FONT)
        } else {
            model.style.font
        };
        let margin = scale(20);
        let height = scale(36);
        let bottom = client.bottom - margin - height;
        let body = CreateWindowExW(
            0,
            windows_sys::w!("EDIT"),
            text.as_ptr(),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
            margin,
            margin,
            client.right - margin * 2,
            (bottom - margin * 2).max(1),
            hwnd,
            BODY as HMENU,
            instance,
            null(),
        );
        SendMessageW(body, WM_SETFONT, font as usize, 1);
        let buttons = if model.confirm {
            &[(IDNO, "No"), (IDYES, "Yes")][..]
        } else {
            &[(IDOK, "OK")][..]
        };
        let button_width = scale(90);
        for (index, (id, label)) in buttons.iter().rev().enumerate() {
            let control = CreateWindowExW(
                0,
                windows_sys::w!("BUTTON"),
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
                client.right - margin - button_width - index as i32 * (button_width + scale(8)),
                bottom,
                button_width,
                height,
                hwnd,
                *id as HMENU,
                instance,
                null(),
            );
            SendMessageW(control, WM_SETFONT, font as usize, 1);
        }
        let default = if model.confirm { IDNO } else { IDOK };
        SendMessageW(hwnd, DM_SETDEFID, default as usize, 0);
        SetFocus(GetDlgItem(hwnd, default));
        return 0;
    }
    let Some(model) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Prompt<'_>).as_ref() else {
        return 0;
    };
    let style = &model.style;
    match msg {
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            SetBkColor(w as HDC, style.background);
            SetTextColor(w as HDC, style.text);
            return model.brush as isize;
        }
        WM_DRAWITEM if l != 0 => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let (fill, ink) = if item.CtlID as i32 == IDNO {
                (style.surface, style.text)
            } else {
                (style.accent, style.on_accent)
            };
            if let Some(canvas) = &model.canvas {
                let _ = canvas.paint(item.hDC, item.rcItem, style.background, |canvas| {
                    canvas.pill(
                        item.rcItem,
                        fill,
                        (item.itemState & ODS_FOCUS != 0).then_some(ink),
                    );
                });
            }
            let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
            let old = SelectObject(item.hDC, font);
            SetBkMode(item.hDC, TRANSPARENT as i32);
            SetTextColor(item.hDC, ink);
            let mut label = [0u16; 16];
            let count = GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
            let mut rect = item.rcItem;
            DrawTextW(
                item.hDC,
                label.as_ptr(),
                count,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(item.hDC, old);
            return 1;
        }
        WM_COMMAND if matches!((w & 0xffff) as i32, IDYES | IDNO | IDOK | IDCANCEL) => {
            EndDialog(hwnd, (w & 0xffff) as isize);
        }
        WM_CLOSE => {
            EndDialog(hwnd, IDCANCEL as isize);
        }
        _ => return 0,
    }
    1
}
