use crate::chrome::Canvas;
use std::{
    cell::{OnceCell, RefCell},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const CLASS: *const u16 = windows_sys::w!("SuperMD.Tooltip");

struct Tip {
    text: Vec<u16>,
    surface: u32,
    ink: u32,
    font: HFONT,
    canvas: OnceCell<Option<Canvas>>,
}

pub unsafe fn create(owner: HWND, instance: HINSTANCE) -> HWND {
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: CLASS,
        ..Default::default()
    });
    CreateWindowExW(
        WS_EX_TRANSPARENT,
        CLASS,
        null(),
        WS_CHILD | WS_CLIPSIBLINGS,
        0,
        0,
        0,
        0,
        owner,
        null_mut(),
        instance,
        null(),
    )
}

pub unsafe fn show(tip: HWND, anchor: HWND, surface: u32, ink: u32, font: HFONT) {
    let Some(model) = state(tip) else { return };
    let owner = GetParent(tip);
    let scale = |value: i32| value * GetDpiForWindow(owner).max(96) as i32 / 96;
    let mut text = [0u16; 140];
    let length = GetWindowTextW(anchor, text.as_mut_ptr(), text.len() as i32);
    if length == 0 {
        return;
    }
    let mut rect = RECT::default();
    GetWindowRect(anchor, &mut rect);
    MapWindowPoints(
        null_mut(),
        owner,
        (&mut rect as *mut RECT).cast::<POINT>(),
        2,
    );
    let mut client = RECT::default();
    GetClientRect(owner, &mut client);
    let width = (length * scale(8) + scale(26)).min(client.right).max(1);
    let height = scale(29);
    let x = ((rect.left + rect.right - width) / 2).clamp(0, client.right - width);
    let y = (rect.bottom + scale(5)).min((client.bottom - height).max(0));
    {
        let mut model = model.borrow_mut();
        model.text = text[..length as usize].to_vec();
        model.surface = surface;
        model.ink = ink;
        model.font = font;
    }
    SetWindowPos(
        tip,
        HWND_TOP,
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    InvalidateRect(tip, null(), 0);
}

unsafe fn state(hwnd: HWND) -> Option<&'static RefCell<Tip>> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Tip>).as_ref()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let model = Tip {
                text: Vec::new(),
                surface: 0,
                ink: 0,
                font: null_mut(),
                canvas: OnceCell::new(),
            };
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                Box::into_raw(Box::new(RefCell::new(model))) as isize,
            );
            0
        }
        WM_NCDESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<Tip>;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            if let Some(model) = state(hwnd) {
                let model = model.borrow();
                let mut area = RECT::default();
                GetClientRect(hwnd, &mut area);
                let painted = model
                    .canvas
                    .get_or_init(|| Canvas::new().ok())
                    .as_ref()
                    .is_some_and(|canvas| {
                        canvas
                            .paint(dc, area, model.surface, |canvas| {
                                canvas.pill(area, model.surface, None)
                            })
                            .is_ok()
                    });
                if !painted {
                    let brush = CreateSolidBrush(model.surface);
                    FillRect(dc, &area, brush);
                    DeleteObject(brush);
                }
                let previous = SelectObject(dc, model.font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, model.ink);
                DrawTextW(
                    dc,
                    model.text.as_ptr(),
                    model.text.len() as i32,
                    &mut area,
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(dc, previous);
            }
            EndPaint(hwnd, &paint);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
