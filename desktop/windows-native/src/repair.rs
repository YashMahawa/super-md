use crate::picker;
use smd_document::repair::Repair;
use std::cell::{Cell, RefCell};
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const LIST: i32 = 2421;
const DETAIL: i32 = 2422;
const SELECT_ALL: i32 = 2423;
const SELECT_NONE: i32 = 2424;

struct Review<'a> {
    repairs: &'a [Repair],
    lines: Vec<usize>,
    ink: u32,
    paper: u32,
    updating: Cell<bool>,
    detail: Cell<Option<usize>>,
    accepted: RefCell<Vec<Repair>>,
}

pub unsafe fn choose(
    owner: HWND,
    source: &str,
    repairs: &[Repair],
    paper: u32,
    ink: u32,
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
        ink,
        paper,
        updating: Cell::new(true),
        detail: Cell::new(None),
        accepted: RefCell::new(Vec::new()),
    };
    let result = picker::dialog(
        owner,
        "Review LaTeX repairs",
        (335, 250),
        0,
        Some(dialog_proc),
        (&state as *const Review<'_>) as isize,
    );
    (result == IDOK as isize).then(|| state.accepted.into_inner())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn set_checked(list: HWND, index: usize, checked: bool) {
    let item = LVITEMW {
        stateMask: LVIS_STATEIMAGEMASK,
        state: (if checked { 2 } else { 1 }) << 12,
        ..Default::default()
    };
    SendMessageW(
        list,
        LVM_SETITEMSTATE,
        index,
        (&item as *const LVITEMW) as isize,
    );
}

unsafe fn checked(list: HWND, index: usize) -> bool {
    SendMessageW(list, LVM_GETITEMSTATE, index, LVIS_STATEIMAGEMASK as isize) == (2 << 12)
}

unsafe fn refresh(dialog: HWND, review: &Review<'_>) {
    let list = GetDlgItem(dialog, LIST);
    let selected = SendMessageW(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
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
    let count = (0..review.repairs.len())
        .filter(|&index| checked(list, index))
        .count();
    let apply = GetDlgItem(dialog, IDOK);
    let label = if count == 1 {
        "Apply 1 repair".to_owned()
    } else {
        format!("Apply {count} repairs")
    };
    SetWindowTextW(apply, wide(&label).as_ptr());
    EnableWindow(apply, i32::from(count > 0));
}

unsafe fn init(dialog: HWND, review: &Review<'_>) -> bool {
    let classes = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    InitCommonControlsEx(&classes);
    let mut rect = Default::default();
    GetClientRect(dialog, &mut rect);
    let width = rect.right - 32;
    let list_height = (rect.bottom - 124) / 2;
    let bottom = rect.bottom - 44;
    let detail_top = 50 + list_height;
    let instance = GetModuleHandleW(null());
    for (id, class, title, style, x, y, w, h) in [
        (SELECT_ALL, "BUTTON", "Select all", 0, 16, 12, 95, 26),
        (SELECT_NONE, "BUTTON", "Select none", 0, 120, 12, 95, 26),
        (
            LIST,
            "SysListView32",
            "",
            LVS_REPORT | LVS_SINGLESEL | LVS_NOCOLUMNHEADER | LVS_SHOWSELALWAYS,
            16,
            42,
            width,
            list_height,
        ),
        (
            DETAIL,
            "EDIT",
            "",
            (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32 | WS_VSCROLL,
            16,
            detail_top,
            width,
            (bottom - detail_top - 8).max(32),
        ),
        (
            IDOK,
            "BUTTON",
            "Apply repairs",
            BS_DEFPUSHBUTTON as u32,
            rect.right - 247,
            bottom,
            136,
            28,
        ),
        (
            IDCANCEL,
            "BUTTON",
            "Cancel",
            0,
            rect.right - 103,
            bottom,
            87,
            28,
        ),
    ] {
        let control = CreateWindowExW(
            if matches!(id, LIST | DETAIL) {
                WS_EX_CLIENTEDGE
            } else {
                0
            },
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
        SendMessageW(
            control,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as usize,
            1,
        );
    }
    let list = GetDlgItem(dialog, LIST);
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        0,
        (LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT) as isize,
    );
    SendMessageW(list, LVM_SETBKCOLOR, 0, review.paper as isize);
    SendMessageW(list, LVM_SETTEXTBKCOLOR, 0, review.paper as isize);
    SendMessageW(list, LVM_SETTEXTCOLOR, 0, review.ink as isize);
    let column = LVCOLUMNW {
        mask: LVCF_WIDTH,
        cx: width - GetSystemMetrics(SM_CXVSCROLL) - 4,
        ..Default::default()
    };
    SendMessageW(
        list,
        LVM_INSERTCOLUMNW,
        0,
        (&column as *const LVCOLUMNW) as isize,
    );
    for (index, repair) in review.repairs.iter().enumerate() {
        let mut label = wide(&format!(
            "Line {}  ·  {}",
            review.lines[index], repair.reason
        ));
        let item = LVITEMW {
            mask: LVIF_TEXT,
            iItem: index as i32,
            pszText: label.as_mut_ptr(),
            ..Default::default()
        };
        if SendMessageW(list, LVM_INSERTITEMW, 0, (&item as *const LVITEMW) as isize) < 0 {
            return false;
        }
    }
    set_checked(list, usize::MAX, true);
    let focus = LVITEMW {
        stateMask: LVIS_FOCUSED | LVIS_SELECTED,
        state: LVIS_FOCUSED | LVIS_SELECTED,
        ..Default::default()
    };
    SendMessageW(
        list,
        LVM_SETITEMSTATE,
        0,
        (&focus as *const LVITEMW) as isize,
    );
    review.updating.set(false);
    refresh(dialog, review);
    SendMessageW(dialog, DM_SETDEFID, IDOK as usize, 0);
    SetFocus(list);
    true
}

unsafe extern "system" fn dialog_proc(
    dialog: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if msg == WM_INITDIALOG {
        let review = &*(lparam as *const Review<'_>);
        SetWindowLongPtrW(dialog, GWLP_USERDATA, lparam);
        if !init(dialog, review) {
            EndDialog(dialog, 0);
        }
        return 0;
    }
    let Some(review) = (GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const Review<'_>).as_ref()
    else {
        return 0;
    };
    match (msg, (wparam & 0xffff) as i32) {
        (WM_NOTIFY, LIST) if lparam != 0 => {
            let notice = &*(lparam as *const NMHDR);
            if notice.code == LVN_ITEMCHANGED && !review.updating.get() {
                refresh(dialog, review);
            }
            return 0;
        }
        (WM_COMMAND, id @ (SELECT_ALL | SELECT_NONE)) => {
            review.updating.set(true);
            set_checked(GetDlgItem(dialog, LIST), usize::MAX, id == SELECT_ALL);
            review.updating.set(false);
            refresh(dialog, review);
        }
        (WM_COMMAND, IDOK) => {
            let list = GetDlgItem(dialog, LIST);
            let mut accepted = review.accepted.borrow_mut();
            accepted.extend(
                review
                    .repairs
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| checked(list, *index))
                    .map(|(_, repair)| repair.clone()),
            );
            if !accepted.is_empty() {
                EndDialog(dialog, IDOK as isize);
            }
        }
        (WM_COMMAND, IDCANCEL) | (WM_CLOSE, _) => {
            EndDialog(dialog, 0);
        }
        _ => return 0,
    }
    1
}
