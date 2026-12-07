use smd_document::editing::fuzzy_score;
use std::cell::RefCell;
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, GetStockObject, InvalidateRect, SetBkColor, SetTextColor,
    DEFAULT_GUI_FONT, HBRUSH, HDC,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const QUERY: i32 = 1001;
const RESULTS: i32 = 1002;

struct Model<'a> {
    choices: &'a [&'a str],
    initial: &'a str,
    command_start: Option<usize>,
    theme: Option<Theme>,
    visible: RefCell<Vec<usize>>,
}

struct Theme {
    background: u32,
    text: u32,
    brush: HBRUSH,
}

impl Drop for Theme {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.brush) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub unsafe fn choose(owner: HWND, title: &str, initial: &str, choices: &[&str]) -> Option<usize> {
    choose_model(owner, title, initial, choices, None, None)
}

pub unsafe fn quick_switcher(
    owner: HWND,
    choices: &[&str],
    command_start: usize,
    background: u32,
    text: u32,
) -> Option<usize> {
    let brush = CreateSolidBrush(background);
    let theme = (!brush.is_null()).then(|| Theme {
        background,
        text,
        brush,
    });
    choose_model(
        owner,
        "Quick switcher",
        "",
        choices,
        Some(command_start),
        theme,
    )
}

unsafe fn choose_model(
    owner: HWND,
    title: &str,
    initial: &str,
    choices: &[&str],
    command_start: Option<usize>,
    theme: Option<Theme>,
) -> Option<usize> {
    let model = Model {
        choices,
        initial,
        command_start,
        theme,
        visible: RefCell::new(Vec::new()),
    };
    let result = dialog(
        owner,
        title,
        (264, 192),
        0,
        Some(dialog_proc),
        (&model as *const Model<'_>) as isize,
    );
    (result > 0).then(|| result as usize - 1)
}

pub unsafe fn dialog(
    owner: HWND,
    title: &str,
    size: (u16, u16),
    extra_style: u32,
    procedure: DLGPROC,
    state: LPARAM,
) -> isize {
    // The template is a standard Win32 dialog with no resource-defined controls.
    // DWORD-aligned storage keeps the variable UTF-16 title correctly aligned.
    let caption = wide(title);
    let mut storage = vec![0u32; (11 + caption.len()).div_ceil(2)];
    let words =
        std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast::<u16>(), storage.len() * 2);
    let style =
        WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32 | DS_CENTER as u32 | extra_style;
    words[0] = style as u16;
    words[1] = (style >> 16) as u16;
    words[7] = size.0; // Width and height are in dialog units.
    words[8] = size.1;
    words[11..11 + caption.len()].copy_from_slice(&caption);
    DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        storage.as_ptr().cast::<DLGTEMPLATE>(),
        owner,
        procedure,
        state,
    )
}

unsafe fn update(dialog: HWND, model: &Model<'_>) {
    let query = GetDlgItem(dialog, QUERY);
    let count = GetWindowTextLengthW(query).clamp(0, 200);
    let mut buffer = vec![0u16; count as usize + 1];
    let used = GetWindowTextW(query, buffer.as_mut_ptr(), buffer.len() as i32);
    let query = String::from_utf16_lossy(&buffer[..used.max(0) as usize]);
    let command = model.command_start.and_then(|_| query.trim_start().strip_prefix('>'));
    let query = command.unwrap_or(&query).trim();
    let choices = model.command_start.map_or(0..model.choices.len(), |start| {
        if command.is_some() { start..model.choices.len() } else { 0..start }
    });
    let mut ranked: Vec<_> = model
        .choices
        .iter()
        .enumerate()
        .filter(|(index, _)| choices.contains(index))
        .filter_map(|(index, name)| fuzzy_score(query, name).map(|score| (score, index)))
        .collect();
    ranked.sort_by_key(|&(score, index)| (std::cmp::Reverse(score), index));
    let list = GetDlgItem(dialog, RESULTS);
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    let mut visible = model.visible.borrow_mut();
    visible.clear();
    for (_, index) in ranked.into_iter().take(100) {
        let name = wide(model.choices[index]);
        if SendMessageW(list, LB_ADDSTRING, 0, name.as_ptr() as isize) >= 0 {
            visible.push(index);
        }
    }
    if !visible.is_empty() {
        SendMessageW(list, LB_SETCURSEL, 0, 0);
    }
    EnableWindow(GetDlgItem(dialog, IDOK), (!visible.is_empty()) as i32);
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    InvalidateRect(list, null(), 1);
}

unsafe extern "system" fn query_proc(
    query: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    list: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(query, Some(query_proc), id);
    }
    if matches!(wparam, 38 | 40) {
        if msg == WM_GETDLGCODE {
            return DLGC_WANTARROWS as isize;
        }
        if msg == WM_KEYDOWN {
            let list = list as HWND;
            let current = SendMessageW(list, LB_GETCURSEL, 0, 0);
            let count = SendMessageW(list, LB_GETCOUNT, 0, 0);
            if count > 0 {
                let next = if wparam == 38 {
                    current - 1
                } else {
                    current + 1
                };
                SendMessageW(list, LB_SETCURSEL, next.clamp(0, count - 1) as usize, 0);
            }
            return 0;
        }
    }
    DefSubclassProc(query, msg, wparam, lparam)
}

unsafe extern "system" fn dialog_proc(
    dialog: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if msg == WM_INITDIALOG {
        let model = &*(lparam as *const Model<'_>);
        SetWindowLongPtrW(dialog, GWLP_USERDATA, lparam);
        let mut rect = Default::default();
        GetClientRect(dialog, &mut rect);
        let pad = 12;
        let button_width = 84;
        let bottom = rect.bottom - 36;
        let instance = GetModuleHandleW(null());
        for (id, class, text, ex_style, style, x, y, width, height) in [
            (
                QUERY,
                "EDIT",
                model.initial,
                WS_EX_CLIENTEDGE,
                ES_AUTOHSCROLL as u32,
                pad,
                pad,
                rect.right - 2 * pad,
                26,
            ),
            (
                RESULTS,
                "LISTBOX",
                "",
                WS_EX_CLIENTEDGE,
                LBS_NOTIFY as u32 | WS_VSCROLL,
                pad,
                46,
                rect.right - 2 * pad,
                bottom - 54,
            ),
            (
                IDOK,
                "BUTTON",
                "Select",
                0,
                BS_DEFPUSHBUTTON as u32,
                rect.right - 2 * (button_width + pad),
                bottom,
                button_width,
                26,
            ),
            (
                IDCANCEL,
                "BUTTON",
                "Cancel",
                0,
                0,
                rect.right - button_width - pad,
                bottom,
                button_width,
                26,
            ),
        ] {
            let control = CreateWindowExW(
                ex_style,
                wide(class).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
                x,
                y,
                width,
                height,
                dialog,
                id as HMENU,
                instance,
                null(),
            );
            if control.is_null() {
                EndDialog(dialog, 0);
                return 1;
            }
            SendMessageW(
                control,
                WM_SETFONT,
                GetStockObject(DEFAULT_GUI_FONT) as usize,
                1,
            );
        }
        let query = GetDlgItem(dialog, QUERY);
        if model.command_start.is_some() {
            SendMessageW(
                query,
                0x1501, // EM_SETCUEBANNER
                1,
                windows_sys::w!("Find a note, or type > for commands") as isize,
            );
        }
        SendMessageW(query, 0x00c5, 200, 0); // EM_LIMITTEXT
        SetWindowSubclass(
            query,
            Some(query_proc),
            1,
            GetDlgItem(dialog, RESULTS) as usize,
        );
        SendMessageW(dialog, DM_SETDEFID, IDOK as usize, 0);
        update(dialog, model);
        SetFocus(query);
        let end = model.initial.encode_utf16().count();
        SendMessageW(query, 0x00b1, end, end as isize); // EM_SETSEL
        return 0;
    }
    let Some(model) = (GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const Model<'_>).as_ref()
    else {
        return 0;
    };
    if matches!(msg, WM_CTLCOLORDLG | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX) {
        if let Some(theme) = &model.theme {
            SetBkColor(wparam as HDC, theme.background);
            SetTextColor(wparam as HDC, theme.text);
            return theme.brush as isize;
        }
    }
    match (msg, (wparam & 0xffff) as i32, (wparam >> 16) as u32) {
        (WM_COMMAND, QUERY, EN_CHANGE) => update(dialog, model),
        (WM_COMMAND, IDOK, _) | (WM_COMMAND, RESULTS, LBN_DBLCLK) => {
            let selected = SendMessageW(GetDlgItem(dialog, RESULTS), LB_GETCURSEL, 0, 0);
            if let Some(index) = model.visible.borrow().get(selected as usize) {
                EndDialog(dialog, (*index + 1) as isize);
            }
        }
        (WM_COMMAND, IDCANCEL, _) | (WM_CLOSE, _, _) => {
            EndDialog(dialog, 0);
        }
        _ => return 0,
    }
    1
}
