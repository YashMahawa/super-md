use crate::chrome::Canvas;
use std::cell::Cell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus},
        WindowsAndMessaging::*,
    },
};

const CLASS: *const u16 = windows_sys::w!("SuperMD.Menu");

pub struct Item {
    pub command: usize,
    pub label: String,
    pub checked: bool,
}

impl Item {
    pub fn new(command: usize, label: impl Into<String>) -> Self {
        Self {
            command,
            label: label.into(),
            checked: false,
        }
    }
}

pub struct Style {
    pub background: u32,
    pub selected: u32,
    pub ink: u32,
    pub font: HFONT,
}

struct Menu<'a> {
    items: &'a [Item],
    style: Style,
    canvas: Option<Canvas>,
    selected: Cell<Option<usize>>,
    result: Cell<Option<usize>>,
    padding: i32,
    row: i32,
}

pub unsafe fn show(owner: HWND, anchor: RECT, items: &[Item], style: Style) -> usize {
    if items.is_empty() {
        return 0;
    }
    let dpi = GetDpiForWindow(owner).max(96) as i32;
    let model = Menu {
        items,
        style,
        canvas: Canvas::new().ok(),
        selected: Cell::new(None),
        result: Cell::new(None),
        padding: 8 * dpi / 96,
        row: 38 * dpi / 96,
    };
    let instance = GetModuleHandleW(null());
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: CLASS,
        ..Default::default()
    });
    let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return 0;
    }
    let work = info.rcWork;
    let width = (300 * dpi / 96).min(work.right - work.left);
    let height = (model.row * items.len() as i32 + model.padding * 2).min(work.bottom - work.top);
    let x = anchor.left.clamp(work.left, work.right - width);
    let preferred_y = if anchor.bottom + height <= work.bottom {
        anchor.bottom
    } else {
        anchor.top - height
    };
    let y = preferred_y.clamp(work.top, work.bottom - height);
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        CLASS,
        windows_sys::w!("Super MD menu"),
        WS_POPUP,
        x,
        y,
        width,
        height,
        owner,
        null_mut(),
        instance,
        (&model as *const Menu<'_>).cast(),
    );
    if hwnd.is_null() {
        return 0;
    }
    ShowWindow(hwnd, SW_SHOW);
    SetFocus(hwnd);
    SetCapture(hwnd);
    let mut event = MSG::default();
    while model.result.get().is_none() {
        let status = GetMessageW(&mut event, null_mut(), 0, 0);
        if status <= 0 {
            if status == 0 {
                PostQuitMessage(event.wParam as i32);
            }
            break;
        }
        TranslateMessage(&event);
        DispatchMessageW(&event);
    }
    ReleaseCapture();
    DestroyWindow(hwnd);
    model.result.get().unwrap_or_default()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(l as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let Some(menu) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu<'_>).as_ref() else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    let select = |index| {
        menu.selected.set(index);
        InvalidateRect(hwnd, null(), 0);
    };
    let command = |index: Option<usize>| index.map_or(0, |i| menu.items[i].command);
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint);
            let mut area = RECT::default();
            GetClientRect(hwnd, &mut area);
            let row_at = |i: usize| {
                let top = menu.padding + menu.row * i as i32;
                RECT {
                    left: menu.padding,
                    top,
                    right: area.right - menu.padding,
                    bottom: top + menu.row,
                }
            };
            let painted = menu.canvas.as_ref().is_some_and(|canvas| {
                canvas
                    .paint(hdc, area, menu.style.background, |canvas| {
                        if let Some(index) = menu.selected.get() {
                            canvas.pill(row_at(index), menu.style.selected, None);
                        }
                    })
                    .is_ok()
            });
            if !painted {
                let brush = CreateSolidBrush(menu.style.background);
                FillRect(hdc, &area, brush);
                DeleteObject(brush);
            }
            let previous = SelectObject(hdc, menu.style.font);
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, menu.style.ink);
            for (index, item) in menu.items.iter().enumerate() {
                let label: Vec<_> = item.label.encode_utf16().collect();
                let mut rect = row_at(index);
                rect.left += menu.padding * 2;
                rect.right -= menu.padding * 3;
                DrawTextW(
                    hdc,
                    label.as_ptr(),
                    label.len() as i32,
                    &mut rect,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                if item.checked {
                    rect.left = rect.right;
                    rect.right += menu.padding * 2;
                    DrawTextW(
                        hdc,
                        [0x2713].as_ptr(),
                        1,
                        &mut rect,
                        DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                    );
                }
            }
            SelectObject(hdc, previous);
            EndPaint(hwnd, &paint);
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let point = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            let mut area = RECT::default();
            GetClientRect(hwnd, &mut area);
            let hit = (PtInRect(&area, point) != 0 && point.y >= menu.padding)
                .then(|| ((point.y - menu.padding) / menu.row) as usize)
                .filter(|&index| index < menu.items.len());
            if msg == WM_LBUTTONUP || (msg == WM_LBUTTONDOWN && hit.is_none()) {
                menu.result.set(Some(command(hit)));
            } else if menu.selected.get() != hit {
                select(hit);
            }
        }
        WM_KEYDOWN => match w {
            0x1b => menu.result.set(Some(0)),
            0x0d => menu.result.set(Some(command(menu.selected.get()))),
            0x26 | 0x28 => {
                let len = menu.items.len();
                select(Some(match (w, menu.selected.get()) {
                    (0x26, Some(index)) => (index + len - 1) % len,
                    (_, Some(index)) => (index + 1) % len,
                    (0x26, None) => len - 1,
                    _ => 0,
                }));
            }
            0x24 => select(Some(0)),
            0x23 => select(Some(menu.items.len() - 1)),
            _ => {}
        },
        WM_CHAR => {
            if let Some(key) = char::from_u32(w as u32).filter(|ch| ch.is_alphanumeric()) {
                let key = key.to_lowercase().to_string();
                let start = menu.selected.get().map_or(0, |index| index + 1);
                select(
                    (start..start + menu.items.len())
                        .map(|i| i % menu.items.len())
                        .find(|&i| menu.items[i].label.to_lowercase().starts_with(&key)),
                );
            }
        }
        WM_ACTIVATE if w & 0xffff == WA_INACTIVE as usize => menu.result.set(Some(0)),
        WM_CAPTURECHANGED | WM_CLOSE | WM_NCDESTROY => {
            if menu.result.get().is_none() {
                menu.result.set(Some(0));
            }
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}
