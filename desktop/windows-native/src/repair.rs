use crate::{chrome::Canvas, picker, prompt::Style};
use smd_document::repair::Repair;
use std::{
    cell::{Cell, RefCell},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const LIST: i32 = 2421;
const DETAIL: i32 = 2422;
const SELECT_ALL: i32 = 2423;
const SELECT_NONE: i32 = 2424;
const TOGGLE: usize = 2425;

struct Review<'a> {
    repairs: &'a [Repair],
    lines: Vec<usize>,
    style: Style,
    background: HBRUSH,
    canvas: Option<Canvas>,
    checked: RefCell<Vec<bool>>,
    detail: Cell<Option<usize>>,
}

impl Drop for Review<'_> {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.background);
        }
    }
}

pub unsafe fn choose(
    owner: HWND,
    source: &str,
    repairs: &[Repair],
    style: Style,
) -> Option<Vec<Repair>> {
    let line_ends: Vec<_> = source
        .match_indices('\n')
        .map(|(offset, _)| offset)
        .collect();
    let state = Review {
        repairs,
        lines: repairs
            .iter()
            .map(|repair| line_ends.partition_point(|&offset| offset < repair.from) + 1)
            .collect(),
        background: CreateSolidBrush(style.background),
        canvas: Canvas::new().ok(),
        style,
        checked: RefCell::new(vec![true; repairs.len()]),
        detail: Cell::new(None),
    };
    let result = picker::dialog(
        owner,
        "Review LaTeX repairs",
        (335, 250),
        0,
        Some(dialog_proc),
        (&state as *const Review<'_>) as isize,
    );
    (result == IDOK as isize).then(|| {
        repairs
            .iter()
            .zip(state.checked.borrow().iter())
            .filter_map(|(repair, &checked)| checked.then(|| repair.clone()))
            .collect()
    })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn refresh(dialog: HWND, review: &Review<'_>) {
    let list = GetDlgItem(dialog, LIST);
    let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
    let index = (selected >= 0).then_some(selected as usize);
    if review.detail.replace(index) != index {
        let preview = index
            .and_then(|index| review.repairs.get(index))
            .map_or_else(String::new, |repair| {
                format!(
                    "Proposed change\r\n{}\r\n\r\nOriginal source\r\n{}",
                    repair.after.replace('\n', "\r\n"),
                    repair.before.replace('\n', "\r\n")
                )
            });
        SetWindowTextW(GetDlgItem(dialog, DETAIL), wide(&preview).as_ptr());
    }
    let count = review
        .checked
        .borrow()
        .iter()
        .filter(|&&checked| checked)
        .count();
    let apply = GetDlgItem(dialog, IDOK);
    let label = if count == 1 {
        "Apply 1 repair".to_owned()
    } else {
        format!("Apply {count} repairs")
    };
    SetWindowTextW(apply, wide(&label).as_ptr());
    EnableWindow(apply, i32::from(count > 0));
    InvalidateRect(list, null(), 0);
}

unsafe fn init(dialog: HWND, review: &Review<'_>) -> bool {
    let mut rect = RECT::default();
    GetClientRect(dialog, &mut rect);
    let scale = |value| value * GetDpiForWindow(dialog).max(96) as i32 / 96;
    let margin = scale(16);
    let width = rect.right - 2 * margin;
    let list_height = (rect.bottom - scale(124)) / 2;
    let bottom = rect.bottom - scale(52);
    let detail_top = scale(59) + list_height;
    let instance = GetModuleHandleW(null());
    for (id, class, title, style, x, y, w, h) in [
        (
            SELECT_ALL,
            "BUTTON",
            "Select all",
            BS_OWNERDRAW as u32,
            margin,
            scale(12),
            scale(95),
            scale(32),
        ),
        (
            SELECT_NONE,
            "BUTTON",
            "Select none",
            BS_OWNERDRAW as u32,
            scale(120),
            scale(12),
            scale(108),
            scale(32),
        ),
        (
            LIST,
            "LISTBOX",
            "",
            (LBS_NOTIFY | LBS_HASSTRINGS | LBS_OWNERDRAWFIXED) as u32,
            margin,
            scale(50),
            width,
            list_height,
        ),
        (
            DETAIL,
            "EDIT",
            "",
            (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
            margin,
            detail_top,
            width,
            (bottom - detail_top - scale(10)).max(scale(32)),
        ),
        (
            IDOK,
            "BUTTON",
            "Apply repairs",
            BS_OWNERDRAW as u32,
            rect.right - scale(247),
            bottom,
            scale(136),
            scale(36),
        ),
        (
            IDCANCEL,
            "BUTTON",
            "Cancel",
            BS_OWNERDRAW as u32,
            rect.right - scale(103),
            bottom,
            scale(87),
            scale(36),
        ),
    ] {
        let control = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
            x,
            y,
            w,
            h,
            dialog,
            id as HMENU,
            instance,
            null(),
        );
        if control.is_null() {
            return false;
        }
        SendMessageW(control, WM_SETFONT, review.style.font as usize, 1);
    }
    let list = GetDlgItem(dialog, LIST);
    SendMessageW(list, LB_SETITEMHEIGHT, 0, scale(34) as isize);
    SetWindowSubclass(list, Some(picker::list_proc), 1, 0);
    SetWindowSubclass(list, Some(list_proc), 2, 0);
    for (index, repair) in review.repairs.iter().enumerate() {
        let label = wide(&format!(
            "Line {}  ·  {}",
            review.lines[index], repair.reason
        ));
        if SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize) < 0 {
            return false;
        }
    }
    SendMessageW(list, LB_SETCURSEL, 0, 0);
    refresh(dialog, review);
    SendMessageW(dialog, DM_SETDEFID, IDOK as usize, 0);
    SetFocus(list);
    true
}

unsafe extern "system" fn list_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(list_proc), id);
    }
    let toggle = if msg == WM_KEYDOWN && w == 32 {
        SendMessageW(hwnd, LB_GETCURSEL, 0, 0)
    } else if msg == WM_LBUTTONDBLCLK
        || (msg == WM_LBUTTONUP
            && (l as i16 as i32) < 39 * GetDpiForWindow(hwnd).max(96) as i32 / 96)
    {
        let hit = SendMessageW(hwnd, LB_ITEMFROMPOINT, 0, l);
        if hit >> 16 == 0 {
            hit & 0xffff
        } else {
            -1
        }
    } else {
        -1
    };
    if toggle >= 0 {
        PostMessageW(GetParent(hwnd), WM_COMMAND, TOGGLE, toggle);
        return 0;
    }
    DefSubclassProc(hwnd, msg, w, l)
}

unsafe fn draw(review: &Review<'_>, item: &DRAWITEMSTRUCT) {
    let style = &review.style;
    let list = item.CtlID as i32 == LIST;
    let active = item.itemState & ODS_DISABLED == 0;
    let selected = item.itemState & ODS_SELECTED != 0;
    let focused = item.itemState & ODS_FOCUS != 0;
    let checked = list
        && review
            .checked
            .borrow()
            .get(item.itemID as usize)
            .copied()
            .unwrap_or(false);
    let primary = item.CtlID as i32 == IDOK && active;
    let scale = |value| value * GetDpiForWindow(item.hwndItem).max(96) as i32 / 96;
    let area = item.rcItem;
    if let Some(canvas) = &review.canvas {
        let _ = canvas.paint(item.hDC, area, style.background, |canvas| {
            let rect = RECT {
                left: 1,
                top: 1,
                right: area.right - area.left - 1,
                bottom: area.bottom - area.top - 1,
            };
            if !list || selected {
                canvas.pill(
                    rect,
                    if primary { style.accent } else { style.surface },
                    focused.then_some(style.accent),
                );
            }
            if list {
                let inset = (area.bottom - area.top - scale(18)) / 2;
                let mark = RECT {
                    left: scale(10),
                    top: inset,
                    right: scale(28),
                    bottom: inset + scale(18),
                };
                canvas.pill(
                    mark,
                    if checked {
                        style.accent
                    } else {
                        style.background
                    },
                    Some(style.accent),
                );
            }
        });
    }
    let old = SelectObject(item.hDC, style.font);
    SetBkMode(item.hDC, TRANSPARENT as i32);
    if checked {
        let mut rect = RECT {
            left: area.left + scale(10),
            right: area.left + scale(28),
            ..area
        };
        SetTextColor(item.hDC, style.on_accent);
        DrawTextW(
            item.hDC,
            [0x2713].as_ptr(),
            1,
            &mut rect,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
    }
    SetTextColor(item.hDC, if primary { style.on_accent } else { style.text });
    let mut rect = area;
    let label = if list {
        let index = item.itemID as usize;
        rect.left += scale(41);
        rect.right -= scale(8);
        review.repairs.get(index).map_or_else(Vec::new, |repair| {
            wide(&format!(
                "Line {}  ·  {}",
                review.lines[index], repair.reason
            ))
        })
    } else {
        let mut label = [0u16; 60];
        let count =
            GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32).max(0) as usize;
        label[..=count].to_vec()
    };
    if !label.is_empty() {
        DrawTextW(
            item.hDC,
            label.as_ptr(),
            -1,
            &mut rect,
            DT_SINGLELINE
                | DT_VCENTER
                | DT_END_ELLIPSIS
                | DT_NOPREFIX
                | if list { DT_LEFT } else { DT_CENTER },
        );
    }
    SelectObject(item.hDC, old);
}

unsafe extern "system" fn dialog_proc(dialog: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        let review = &*(l as *const Review<'_>);
        SetWindowLongPtrW(dialog, GWLP_USERDATA, l);
        if !init(dialog, review) {
            EndDialog(dialog, 0);
        }
        return 0;
    }
    let Some(review) = (GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const Review<'_>).as_ref()
    else {
        return 0;
    };
    match (msg, (w & 0xffff) as i32) {
        (WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX, _) => {
            SetBkColor(w as HDC, review.style.background);
            SetTextColor(w as HDC, review.style.text);
            return review.background as isize;
        }
        (WM_DRAWITEM, _) if l != 0 => draw(review, &*(l as *const DRAWITEMSTRUCT)),
        (WM_COMMAND, LIST) => refresh(dialog, review),
        (WM_COMMAND, id @ (SELECT_ALL | SELECT_NONE)) => {
            review.checked.borrow_mut().fill(id == SELECT_ALL);
            refresh(dialog, review);
        }
        (WM_COMMAND, id) if id as usize == TOGGLE => {
            if let Some(checked) = review.checked.borrow_mut().get_mut(l as usize) {
                *checked = !*checked;
            }
            refresh(dialog, review);
        }
        (WM_COMMAND, IDOK) if review.checked.borrow().iter().any(|checked| *checked) => {
            EndDialog(dialog, IDOK as isize);
        }
        (WM_COMMAND, IDCANCEL) | (WM_CLOSE, _) => {
            EndDialog(dialog, 0);
        }
        _ => return 0,
    }
    1
}
