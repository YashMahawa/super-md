use crate::chrome::Canvas;
use smd_document::editing::fuzzy_score;
use std::cell::RefCell;
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const QUERY: i32 = 1001;
const RESULTS: i32 = 1002;

struct Model<'a> {
    choices: &'a [&'a str],
    initial: &'a str,
    command_start: Option<usize>,
    theme: Theme,
    chrome: Option<Canvas>,
    visible: RefCell<Vec<usize>>,
    /// Full-text search: plain substring matches, ignoring case.
    literal: bool,
}

struct Theme {
    background: u32,
    text: u32,
    brush: HBRUSH,
    control: u32,
    control_brush: HBRUSH,
}

impl Drop for Theme {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.brush);
            DeleteObject(self.control_brush);
        }
    }
}

impl Theme {
    unsafe fn new(background: u32, text: u32) -> Self {
        let tone = |shift: usize| {
            let base = (background >> shift) & 255;
            let ink = (text >> shift) & 255;
            ((base * 91 + ink * 9) / 100) << shift
        };
        let control = tone(0) | tone(8) | tone(16);
        Self {
            background,
            text,
            control,
            brush: CreateSolidBrush(background),
            control_brush: CreateSolidBrush(control),
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub unsafe fn choose(owner: HWND, title: &str, initial: &str, choices: &[&str]) -> Option<usize> {
    let choices: Vec<&str> = choices.iter().map(|choice| crate::i18n::tr(choice)).collect();
    choose_model(owner, crate::i18n::tr(title), initial, &choices, None, None)
}

thread_local! {
    static LITERAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static LAST_QUERY: RefCell<String> = const { RefCell::new(String::new()) };
}

/// What was typed in the last picker, for showing the match in the note.
pub fn last_query() -> String {
    LAST_QUERY.with(|query| query.borrow().clone())
}

/// Search every line of the workspace's notes, as GTK's Search in folder.
pub unsafe fn search(owner: HWND, lines: &[&str], background: u32, text: u32) -> Option<usize> {
    LITERAL.with(|literal| literal.set(true));
    choose_model(owner, crate::i18n::tr("Search across notes"), "", lines, None, Some(Theme::new(background, text)))
}

pub unsafe fn quick_switcher(
    owner: HWND,
    choices: &[&str],
    command_start: usize,
    background: u32,
    text: u32,
) -> Option<usize> {
    let theme = Theme::new(background, text);
    choose_model(
        owner,
        "Quick switcher",
        "",
        choices,
        Some(command_start),
        Some(theme),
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
        theme: theme.unwrap_or_else(|| Theme::new(0x00f5eef7, 0x00322834)),
        chrome: Canvas::new().ok(),
        visible: RefCell::new(Vec::new()),
        literal: LITERAL.with(|literal| literal.replace(false)),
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
    let command = model
        .command_start
        .and_then(|_| query.trim_start().strip_prefix('>'));
    let query = command.unwrap_or(&query).trim();
    LAST_QUERY.with(|last| *last.borrow_mut() = query.to_owned());
    let choices = model.command_start.map_or(0..model.choices.len(), |start| {
        if command.is_some() {
            start..model.choices.len()
        } else {
            0..start
        }
    });
    let mut ranked: Vec<_> = model
        .choices
        .iter()
        .enumerate()
        .filter(|(index, _)| choices.contains(index))
        .filter_map(|(index, name)| {
            if model.literal {
                if query.chars().count() < 2 {
                    return None;
                }
                let lower = name.to_lowercase();
                let at = lower.find(&query.to_lowercase())?;
                return Some((-(at.min(10_000) as i64) as _, index));
            }
            fuzzy_score(query, name).map(|score| (score, index))
        })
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

pub(crate) unsafe extern "system" fn list_proc(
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
    if msg == WM_MOUSEWHEEL {
        let top = SendMessageW(hwnd, LB_GETTOPINDEX, 0, 0);
        let count = SendMessageW(hwnd, LB_GETCOUNT, 0, 0);
        let delta = -((w >> 16) as i16 as isize) / 40;
        if count > 0 {
            SendMessageW(
                hwnd,
                LB_SETTOPINDEX,
                (top + delta).clamp(0, count - 1) as usize,
                0,
            );
        }
        return 0;
    }
    DefSubclassProc(hwnd, msg, w, l)
}

unsafe fn draw(model: &Model<'_>, item: &DRAWITEMSTRUCT) {
    let mut rect = item.rcItem;
    let list = item.CtlID as i32 == RESULTS;
    let selected = item.itemState & ODS_SELECTED != 0;
    let focused = item.itemState & ODS_FOCUS != 0;
    let theme = &model.theme;
    let painted = model.chrome.as_ref().is_some_and(|canvas| {
        canvas
            .paint(item.hDC, rect, theme.background, |canvas| {
                if !list || selected || focused {
                    canvas.pill(
                        RECT {
                            left: 1,
                            top: 1,
                            right: rect.right - rect.left - 1,
                            bottom: rect.bottom - rect.top - 1,
                        },
                        theme.control,
                        focused.then_some(theme.text),
                    );
                }
            })
            .is_ok()
    });
    if !painted {
        FillRect(
            item.hDC,
            &rect,
            if selected {
                theme.control_brush
            } else {
                theme.brush
            },
        );
    }
    let mut buffer;
    let length;
    if list {
        let size = SendMessageW(item.hwndItem, LB_GETTEXTLEN, item.itemID as usize, 0);
        if size < 0 {
            return;
        }
        buffer = vec![0u16; size as usize + 1];
        length = SendMessageW(
            item.hwndItem,
            LB_GETTEXT,
            item.itemID as usize,
            buffer.as_mut_ptr() as isize,
        ) as i32;
        rect.left += 12;
        rect.right -= 8;
    } else {
        buffer = vec![0u16; 32];
        length = GetWindowTextW(item.hwndItem, buffer.as_mut_ptr(), buffer.len() as i32);
    }
    if length > 0 {
        SetBkMode(item.hDC, TRANSPARENT as i32);
        SetTextColor(
            item.hDC,
            if item.itemState & ODS_DISABLED != 0 {
                GetSysColor(COLOR_GRAYTEXT)
            } else {
                theme.text
            },
        );
        DrawTextW(
            item.hDC,
            buffer.as_ptr(),
            length,
            &mut rect,
            DT_VCENTER
                | DT_SINGLELINE
                | DT_END_ELLIPSIS
                | DT_NOPREFIX
                | if list { DT_LEFT } else { DT_CENTER },
        );
    }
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
        let scale = |value: i32| value * GetDpiForWindow(dialog).max(96) as i32 / 96;
        let pad = scale(12);
        let button_width = scale(84);
        let bottom = rect.bottom - scale(44);
        let instance = GetModuleHandleW(null());
        for (id, class, text, ex_style, style, x, y, width, height) in [
            (
                QUERY,
                "EDIT",
                model.initial,
                0,
                ES_AUTOHSCROLL as u32,
                pad,
                pad,
                rect.right - 2 * pad,
                scale(32),
            ),
            (
                RESULTS,
                "LISTBOX",
                "",
                0,
                (LBS_NOTIFY | LBS_HASSTRINGS | LBS_OWNERDRAWFIXED) as u32,
                pad,
                scale(53),
                rect.right - 2 * pad,
                (bottom - scale(60)).max(1),
            ),
            (
                IDOK,
                "BUTTON",
                "Select",
                0,
                BS_OWNERDRAW as u32,
                rect.right - 2 * (button_width + pad),
                bottom,
                button_width,
                scale(32),
            ),
            (
                IDCANCEL,
                "BUTTON",
                "Cancel",
                0,
                BS_OWNERDRAW as u32,
                rect.right - button_width - pad,
                bottom,
                button_width,
                scale(32),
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
                crate::platform::ui_font(dialog) as usize,
                1,
            );
        }
        let list = GetDlgItem(dialog, RESULTS);
        SendMessageW(list, LB_SETITEMHEIGHT, 0, scale(35) as isize);
        SetWindowSubclass(list, Some(list_proc), 1, 0);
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
        let theme = &model.theme;
        let field = msg == WM_CTLCOLOREDIT;
        SetBkColor(
            wparam as HDC,
            if field {
                theme.control
            } else {
                theme.background
            },
        );
        SetTextColor(wparam as HDC, theme.text);
        return if field {
            theme.control_brush as isize
        } else {
            theme.brush as isize
        };
    }
    if msg == WM_MEASUREITEM && lparam != 0 {
        let measure = &mut *(lparam as *mut MEASUREITEMSTRUCT);
        measure.itemHeight = 35 * GetDpiForWindow(dialog).max(96) / 96;
        return 1;
    }
    if msg == WM_DRAWITEM && lparam != 0 {
        draw(model, &*(lparam as *const DRAWITEMSTRUCT));
        return 1;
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
