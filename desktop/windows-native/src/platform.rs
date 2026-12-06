use crate::{
    editor,
    reader::{self, Reader},
    session::Session,
    storage::{self, OpenNote},
};
use smd_document::editing::{self, Edit};
use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::{Dwm::*, Gdi::*};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, DRAWITEMSTRUCT, EM_EMPTYUNDOBUFFER, EM_GETFIRSTVISIBLELINE, EM_GETSEL,
    EM_LINESCROLL, EM_REPLACESEL, EM_SETREADONLY, EM_SETSEL, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX,
    NMHDR, ODS_FOCUS, TCIF_TEXT, TCITEMW, TCM_DELETEALLITEMS, TCM_GETCURSEL, TCM_INSERTITEMW,
    TCM_SETCURSEL, TCN_SELCHANGE,
};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const OPEN: usize = 100;
const READ: usize = 101;
const SOURCE: usize = 102;
const SPLIT: usize = 103;
const SAVE: usize = 104;
const LIVE: usize = 105;
const RECENT: usize = 106;
const SETTINGS: usize = 107;
const SAVE_AS: usize = 108;
const TAB_STRIP: usize = 109;
const LIGHT: usize = 112;
const DARK: usize = 113;
const CLEAR_RECENT: usize = 114;
const RECENT_FIRST: usize = 200;
const EDIT: usize = 110;
const RENDERED: usize = 111;
const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;
const EM_SETEVENTMASK: u32 = WM_USER + 69;
const EM_STREAMIN: u32 = WM_USER + 73;
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const ENM_CHANGE: isize = 1;
const SF_RTF: usize = 2;
#[derive(Clone, Copy)]
struct Palette {
    canvas: u32,
    surface: u32,
    text: u32,
    accent: u32,
    on_accent: u32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            canvas: rgb(28, 26, 32),
            surface: rgb(44, 41, 50),
            text: rgb(232, 226, 239),
            accent: rgb(211, 188, 255),
            on_accent: rgb(55, 33, 93),
        }
    } else {
        Palette {
            canvas: rgb(250, 247, 253),
            surface: rgb(238, 231, 247),
            text: rgb(30, 26, 39),
            accent: rgb(102, 71, 156),
            on_accent: rgb(255, 255, 255),
        }
    }
}

const fn rgb(red: u32, green: u32, blue: u32) -> u32 {
    red | green << 8 | blue << 16
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Read,
    Live,
    Source,
    Split,
}

#[derive(Default)]
struct Document {
    file: Option<OpenNote>,
    draft: Option<String>,
    dirty: bool,
    mode: Mode,
}

impl Document {
    fn path(&self) -> Option<&Path> {
        self.file.as_ref().map(|file| file.path.as_path())
    }

    fn text(&self) -> &str {
        self.draft
            .as_deref()
            .or_else(|| self.file.as_ref().map(OpenNote::markdown))
            .unwrap_or("")
    }
}

struct Window {
    source: Cell<HWND>,
    worker: RefCell<Option<Reader>>,
    tabs: Cell<HWND>,
    inactive: RefCell<Vec<Document>>,
    active: Cell<usize>,
    session: RefCell<Session>,
    session_path: Option<PathBuf>,
    reader: Cell<HWND>,
    buttons: RefCell<Vec<HWND>>,
    mode: Cell<Mode>,
    document: RefCell<Document>,
    populating: Cell<bool>,
    font: HFONT,
}

impl Window {
    unsafe fn add_controls(&self, parent: HWND, instance: HINSTANCE) -> bool {
        for (id, name) in [
            (OPEN, "Open…"),
            (RECENT, "Recent"),
            (READ, "Read"),
            (LIVE, "Live"),
            (SOURCE, "Source"),
            (SPLIT, "Split"),
            (SAVE, "Save"),
            (SETTINGS, "Settings"),
        ] {
            let button = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(name).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
                0,
                0,
                0,
                0,
                parent,
                id as HMENU,
                instance,
                null(),
            );
            if button.is_null() {
                return false;
            }
            self.buttons.borrow_mut().push(button);
        }
        let tabs = CreateWindowExW(
            0,
            wide("SysTabControl32").as_ptr(),
            null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            parent,
            TAB_STRIP as HMENU,
            instance,
            null(),
        );
        if tabs.is_null() {
            return false;
        }
        self.tabs.set(tabs);
        SendMessageW(tabs, WM_SETFONT, self.font as usize, 1);
        for (field, id, extra) in [
            (&self.source, EDIT, 0),
            (&self.reader, RENDERED, ES_READONLY),
        ] {
            let widget = CreateWindowExW(
                0,
                wide("RICHEDIT50W").as_ptr(),
                null(),
                WS_CHILD | WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | extra) as u32,
                0,
                0,
                0,
                0,
                parent,
                id as HMENU,
                instance,
                null(),
            );
            if widget.is_null() {
                return false;
            }
            field.set(widget);
            SendMessageW(widget, WM_SETFONT, self.font as usize, 1);
        }
        SendMessageW(self.source.get(), EM_SETEVENTMASK, 0, ENM_CHANGE);
        SendMessageW(self.source.get(), EM_EXLIMITTEXT, 0, i32::MAX as isize);
        self.worker.replace(Some(Reader::new(parent as usize)));
        self.apply_theme(parent);
        true
    }

    unsafe fn layout(&self, parent: HWND) {
        let mut client = RECT::default();
        GetClientRect(parent, &mut client);
        let width = client.right.max(0);
        let top = self.scale(parent, 100);
        let height = (client.bottom - top).max(0);
        let buttons = self.buttons.borrow().clone();
        MoveWindow(self.tabs.get(), 0, 0, width, self.scale(parent, 34), 1);
        for (index, button) in buttons.into_iter().enumerate() {
            let slots = [0, 1, 3, 4, 5, 6, 8, 9];
            let gap = self.scale(parent, 6);
            let cell = width / 10;
            MoveWindow(
                button,
                cell * slots[index] + gap,
                self.scale(parent, 47),
                (cell - gap * 2).max(0),
                self.scale(parent, 39),
                1,
            );
            InvalidateRect(button, null(), 1);
        }
        let mode = self.mode.get();
        let divider = (width / 2 - 2).max(0);
        let read_width = width.min(self.scale(parent, 960));
        let (rx, rw) = if mode == Mode::Split {
            (divider + 4, divider)
        } else {
            ((width - read_width) / 2, read_width)
        };
        MoveWindow(
            self.source.get(),
            0,
            top,
            if mode == Mode::Split { divider } else { width },
            height,
            1,
        );
        MoveWindow(self.reader.get(), rx, top, rw, height, 1);
        ShowWindow(
            self.source.get(),
            if mode == Mode::Read { SW_HIDE } else { SW_SHOW },
        );
        ShowWindow(
            self.reader.get(),
            if matches!(mode, Mode::Live | Mode::Source) {
                SW_HIDE
            } else {
                SW_SHOW
            },
        );
    }

    unsafe fn draw_button(&self, item: &DRAWITEMSTRUCT) {
        let label = match item.CtlID as usize {
            OPEN => "Open…",
            RECENT => "Recent",
            READ => "Read",
            LIVE => "Live",
            SOURCE => "Source",
            SPLIT => "Split",
            SAVE => "Save",
            SETTINGS => "Settings",
            _ => return,
        };
        let active = matches!(
            (item.CtlID as usize, self.mode.get()),
            (READ, Mode::Read) | (LIVE, Mode::Live) | (SOURCE, Mode::Source) | (SPLIT, Mode::Split)
        );
        let colors = self.colors();
        let background = CreateSolidBrush(colors.canvas);
        FillRect(item.hDC, &item.rcItem, background);
        DeleteObject(background);
        let color = if active {
            colors.accent
        } else {
            colors.surface
        };
        let brush = CreateSolidBrush(color);
        let old_brush = SelectObject(item.hDC, brush);
        let old_pen = SelectObject(item.hDC, GetStockObject(NULL_PEN));
        let old_font = SelectObject(item.hDC, self.font);
        let mut rect = item.rcItem;
        RoundRect(
            item.hDC,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            32,
            32,
        );
        SetBkMode(item.hDC, TRANSPARENT as i32);
        SetTextColor(
            item.hDC,
            if active {
                colors.on_accent
            } else {
                colors.text
            },
        );
        DrawTextW(
            item.hDC,
            wide(label).as_ptr(),
            -1,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        if item.itemState & ODS_FOCUS != 0 {
            rect.left += 12;
            rect.right -= 12;
            rect.top += 6;
            rect.bottom -= 6;
            DrawFocusRect(item.hDC, &rect);
        }
        SelectObject(item.hDC, old_font);
        SelectObject(item.hDC, old_pen);
        SelectObject(item.hDC, old_brush);
        DeleteObject(brush);
    }

    fn colors(&self) -> Palette {
        palette(self.session.borrow().dark)
    }

    unsafe fn scale(&self, hwnd: HWND, value: i32) -> i32 {
        value * (GetDpiForWindow(hwnd).max(96) as i32) / 96
    }

    unsafe fn apply_theme(&self, hwnd: HWND) {
        let dark = i32::from(self.session.borrow().dark);
        let mica = DWMSBT_MAINWINDOW;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            4,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&mica as *const i32).cast(),
            4,
        );
        let colors = self.colors();
        for edit in [self.source.get(), self.reader.get()] {
            SendMessageW(edit, EM_SETBKGNDCOLOR, 0, colors.canvas as isize);
        }
        let format = CharFormat::color(colors.text);
        SendMessageW(
            self.source.get(),
            WM_USER + 68,
            4,
            (&format as *const CharFormat) as isize,
        );
        InvalidateRect(hwnd, null(), 1);
    }

    fn document_paths(&self) -> Vec<PathBuf> {
        let inactive = self.inactive.borrow();
        let current = self.document.borrow();
        let mut ordered: Vec<_> = inactive.iter().collect();
        ordered.insert(self.active.get(), &current);
        ordered
            .into_iter()
            .filter_map(|doc| doc.path().map(Path::to_owned))
            .collect()
    }

    fn persist(&self) -> anyhow::Result<()> {
        let Some(path) = self.session_path.as_deref() else {
            return Ok(());
        };
        let mut session = self.session.borrow_mut();
        session.paths = self.document_paths();
        session.active = self.document.borrow().path().map(Path::to_owned);
        session.write(path)
    }

    unsafe fn refresh_tabs(&self, parent: HWND) {
        let tabs = self.tabs.get();
        let inactive = self.inactive.borrow();
        let current = self.document.borrow();
        let mut ordered: Vec<_> = inactive.iter().collect();
        ordered.insert(self.active.get(), &current);
        SendMessageW(tabs, TCM_DELETEALLITEMS, 0, 0);
        for (index, doc) in ordered.into_iter().enumerate() {
            let mut name = wide(&label(doc));
            let item = TCITEMW {
                mask: TCIF_TEXT,
                pszText: name.as_mut_ptr(),
                ..Default::default()
            };
            SendMessageW(
                tabs,
                TCM_INSERTITEMW,
                index,
                (&item as *const TCITEMW) as isize,
            );
        }
        SendMessageW(tabs, TCM_SETCURSEL, self.active.get(), 0);
        drop(current);
        drop(inactive);
        self.title(parent);
    }

    unsafe fn stash(&self) {
        if self.document.borrow().dirty {
            let draft = self.source_text();
            self.document.borrow_mut().draft = Some(draft);
        }
        self.document.borrow_mut().mode = self.mode.get();
    }

    unsafe fn activate(&self, parent: HWND) {
        let (text, mode) = {
            let doc = self.document.borrow();
            (wide(doc.text()), doc.mode)
        };
        self.populating.set(true);
        SetWindowTextW(self.source.get(), text.as_ptr());
        SendMessageW(self.source.get(), EM_EMPTYUNDOBUFFER, 0, 0);
        self.populating.set(false);
        SendMessageW(
            self.reader.get(),
            EM_LINESCROLL,
            0,
            -SendMessageW(self.reader.get(), EM_GETFIRSTVISIBLELINE, 0, 0),
        );
        self.show_mode(parent, mode);
        self.refresh_tabs(parent);
    }

    unsafe fn select(&self, parent: HWND, requested: usize) {
        let previous = self.active.get();
        if previous == requested || requested > self.inactive.borrow().len() {
            return;
        }
        self.stash();
        let target = if requested > previous {
            requested - 1
        } else {
            requested
        };
        let mut inactive = self.inactive.borrow_mut();
        let doc = inactive.remove(target);
        let old = self.document.replace(doc);
        inactive.insert(
            if previous > requested {
                previous - 1
            } else {
                previous
            },
            old,
        );
        self.active.set(requested);
        drop(inactive);
        self.activate(parent);
    }

    unsafe fn open(&self, parent: HWND, path: PathBuf) {
        let file = match OpenNote::open(&path) {
            Ok(file) => file,
            Err(error) => {
                message(
                    parent,
                    &format!("Could not open {}. {error}", path.display()),
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
        };
        self.session.borrow_mut().remember(&file.path);
        if self.document.borrow().path() == Some(&file.path) {
            return;
        }
        let already_open = self
            .inactive
            .borrow()
            .iter()
            .position(|doc| doc.path() == Some(&file.path));
        if let Some(index) = already_open {
            self.select(parent, index + usize::from(index >= self.active.get()));
            return;
        }
        self.stash();
        let old = self.document.replace(Document {
            file: Some(file),
            ..Default::default()
        });
        if old.file.is_some() || old.dirty {
            let mut inactive = self.inactive.borrow_mut();
            inactive.insert(self.active.get(), old);
            self.active.set(inactive.len());
        }
        self.activate(parent);
    }

    unsafe fn popup(&self, parent: HWND, anchor: usize) -> usize {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        if anchor == RECENT {
            let session = self.session.borrow();
            for (index, path) in session.recent.iter().enumerate() {
                let name = path.to_string_lossy().replace('&', "&&");
                AppendMenuW(menu, MF_STRING, RECENT_FIRST + index, wide(&name).as_ptr());
            }
            AppendMenuW(
                menu,
                MF_STRING
                    | if session.recent.is_empty() {
                        MF_GRAYED
                    } else {
                        0
                    },
                CLEAR_RECENT,
                wide("Clear recent notes").as_ptr(),
            );
        } else {
            let dark = self.session.borrow().dark;
            AppendMenuW(
                menu,
                if dark { MF_STRING } else { MF_CHECKED },
                LIGHT,
                wide("Light").as_ptr(),
            );
            AppendMenuW(
                menu,
                if dark { MF_CHECKED } else { MF_STRING },
                DARK,
                wide("Dark").as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, SAVE_AS, wide("Save as…").as_ptr());
        }
        let mut rect = RECT::default();
        GetWindowRect(GetDlgItem(parent, anchor as i32), &mut rect);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            rect.left,
            rect.bottom,
            0,
            parent,
            null(),
        );
        DestroyMenu(menu);
        command as usize
    }

    unsafe fn source_text(&self) -> String {
        let edit = self.source.get();
        let length = GetWindowTextLengthW(edit);
        let mut buffer = vec![0; length as usize + 1];
        let read = GetWindowTextW(edit, buffer.as_mut_ptr(), length + 1);
        String::from_utf16_lossy(&buffer[..read as usize])
            .replace("\r\n", "\n")
            .replace('\r', "\n")
    }

    unsafe fn selection(&self, text: &str) -> (usize, usize) {
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(
            self.source.get(),
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        );
        (
            editor::utf16_to_char(text, start as usize),
            editor::utf16_to_char(text, end as usize),
        )
    }

    unsafe fn apply_edit(&self, text: &str, edit: Edit) {
        let hwnd = self.source.get();
        let start = editor::char_to_utf16(text, edit.start);
        let end = editor::char_to_utf16(text, edit.end);
        if start != end || !edit.text.is_empty() {
            SendMessageW(hwnd, EM_SETSEL, start, end as isize);
            SendMessageW(hwnd, EM_REPLACESEL, 1, wide(&edit.text).as_ptr() as isize);
        }
        let after = self.source_text();
        SendMessageW(
            hwnd,
            EM_SETSEL,
            editor::char_to_utf16(&after, edit.select.0),
            editor::char_to_utf16(&after, edit.select.1) as isize,
        );
    }

    unsafe fn edit_key(&self, event: &MSG) -> bool {
        if event.hwnd != self.source.get() || self.mode.get() == Mode::Source {
            return false;
        }
        let action = match (event.message, event.wParam) {
            (WM_KEYDOWN, 66 | 73 | 75) if GetKeyState(VK_CONTROL as i32) < 0 => event.wParam,
            (WM_CHAR, 13) => 13,
            (WM_CHAR, key)
                if char::from_u32(key as u32)
                    .is_some_and(|ch| editing::pair(ch).is_some() || ")]}".contains(ch)) =>
            {
                key
            }
            _ => return false,
        };
        let text = self.source_text();
        let (start, end) = self.selection(&text);
        let edit = match (event.message, action) {
            (WM_KEYDOWN, 66) => Some(editing::toggle_inline(&text, start, end, "**")),
            (WM_KEYDOWN, 73) => Some(editing::toggle_inline(&text, start, end, "*")),
            (WM_KEYDOWN, 75) => Some(editing::make_link(&text, start, end)),
            (WM_CHAR, 13) => editor::enter_edit(&text, start, end),
            (WM_CHAR, key) => {
                char::from_u32(key as u32).and_then(|ch| editor::pair_edit(&text, start, end, ch))
            }
            _ => None,
        };
        if let Some(edit) = edit {
            self.apply_edit(&text, edit);
            return true;
        }
        false
    }

    unsafe fn show_mode(&self, parent: HWND, mode: Mode) {
        self.mode.set(mode);
        if matches!(mode, Mode::Read | Mode::Split) {
            self.render();
        }
        self.layout(parent);
        SetFocus(if mode == Mode::Read {
            self.reader.get()
        } else {
            self.source.get()
        });
    }

    unsafe fn render(&self) {
        let markdown = if self.document.borrow().dirty {
            self.source_text()
        } else {
            self.document.borrow().text().to_owned()
        };
        let colors = self.colors();
        if let Some(worker) = self.worker.borrow().as_ref() {
            worker.request(markdown, colors.text, colors.accent);
        }
    }

    unsafe fn present(&self) {
        let Some(formatted) = self.worker.borrow().as_ref().and_then(Reader::take) else {
            return;
        };
        let reader = self.reader.get();
        let first_line = SendMessageW(reader, EM_GETFIRSTVISIBLELINE, 0, 0);
        let mut rest = formatted.as_bytes();
        let mut stream = EditStream {
            cookie: &mut rest as *mut &[u8] as usize,
            error: 0,
            read: read_rtf,
        };
        SendMessageW(reader, WM_SETREDRAW, 0, 0);
        SendMessageW(reader, EM_SETREADONLY, 0, 0);
        SendMessageW(
            reader,
            EM_STREAMIN,
            SF_RTF,
            (&mut stream as *mut EditStream) as isize,
        );
        let current_line = SendMessageW(reader, EM_GETFIRSTVISIBLELINE, 0, 0);
        SendMessageW(reader, EM_LINESCROLL, 0, first_line - current_line);
        SendMessageW(reader, EM_SETREADONLY, 1, 0);
        SendMessageW(reader, WM_SETREDRAW, 1, 0);
        windows_sys::Win32::Graphics::Gdi::InvalidateRect(reader, null(), 1);
    }

    unsafe fn title(&self, parent: HWND) {
        let title = format!("{} · Super MD", label(&self.document.borrow()));
        SetWindowTextW(parent, wide(&title).as_ptr());
    }

    unsafe fn save(&self, parent: HWND, save_as: bool) {
        let text = self.source_text();
        let use_new_path = save_as || self.document.borrow().file.is_none();
        let result = if use_new_path {
            let Some(path) = choose_file(parent, true) else {
                return;
            };
            storage::create(&path, text, self.document.borrow().file.as_ref()).map(Some)
        } else {
            let mut doc = self.document.borrow_mut();
            if !doc.dirty {
                return;
            }
            doc.file
                .as_mut()
                .expect("document has a file")
                .save(text)
                .map(|()| None)
        };
        match result {
            Ok(file) => {
                let mut doc = self.document.borrow_mut();
                if let Some(file) = file {
                    doc.file = Some(file);
                }
                doc.draft = None;
                doc.dirty = false;
                if let Some(path) = doc.path() {
                    self.session.borrow_mut().remember(path);
                }
                drop(doc);
                self.refresh_tabs(parent);
            }
            Err(error) => {
                message(
                    parent,
                    &format!("Could not save the note. {error}"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }

    unsafe fn allow_close(&self, parent: HWND) -> bool {
        let dirty =
            self.document.borrow().dirty || self.inactive.borrow().iter().any(|doc| doc.dirty);
        !dirty
            || message(
                parent,
                "Close all tabs and discard unsaved edits?",
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) == IDYES
    }
}

fn label(doc: &Document) -> String {
    let name = doc
        .path()
        .and_then(Path::file_name)
        .unwrap_or(OsStr::new("Untitled"));
    format!(
        "{}{}",
        name.to_string_lossy(),
        if doc.dirty { " •" } else { "" }
    )
}

#[repr(C)]
struct CharFormat {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    color: u32,
    charset: u8,
    pitch: u8,
    face: [u16; 32],
}

impl CharFormat {
    fn color(color: u32) -> Self {
        Self {
            size: std::mem::size_of::<Self>() as u32,
            mask: 0x4000_0000,
            effects: 0,
            height: 0,
            offset: 0,
            color,
            charset: 0,
            pitch: 0,
            face: [0; 32],
        }
    }
}

// The RichEdit callback and all access to the byte slice are synchronous.
#[repr(C, packed(4))]
struct EditStream {
    cookie: usize,
    error: u32,
    read: unsafe extern "system" fn(usize, *mut u8, i32, *mut i32) -> u32,
}

unsafe extern "system" fn read_rtf(
    cookie: usize,
    output: *mut u8,
    capacity: i32,
    written: *mut i32,
) -> u32 {
    let remaining = &mut *(cookie as *mut &[u8]);
    let length = remaining.len().min(capacity.max(0) as usize);
    std::ptr::copy_nonoverlapping(remaining.as_ptr(), output, length);
    *remaining = &remaining[length..];
    *written = length as i32;
    0
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn message(parent: HWND, text: &str, style: u32) -> i32 {
    MessageBoxW(
        parent,
        wide(text).as_ptr(),
        wide("Super MD").as_ptr(),
        style,
    )
}

unsafe fn choose_file(parent: HWND, save: bool) -> Option<PathBuf> {
    let mut file = vec![0_u16; 32_768];
    let filters = wide("Super MD notes\0*.md;*.fmd;*.smd;*.markdown\0All files\0*.*\0\0");
    let suffix = wide("md");
    let mut options = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: parent,
        lpstrFilter: filters.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrDefExt: suffix.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | if save { 0 } else { OFN_FILEMUSTEXIST },
        ..std::mem::zeroed()
    };
    let accepted = if save {
        GetSaveFileNameW(&mut options)
    } else {
        GetOpenFileNameW(&mut options)
    };
    if accepted == 0 {
        return None;
    }
    let end = file.iter().position(|&unit| unit == 0)?;
    Some(PathBuf::from(OsString::from_wide(&file[..end])))
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let setup = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, setup.lpCreateParams as isize);
    }
    let Some(window) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window).as_ref() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    match msg {
        WM_CREATE => {
            if !window.add_controls(hwnd, (*(lparam as *const CREATESTRUCTW)).hInstance) {
                return -1;
            }
            window.layout(hwnd);
        }
        WM_SIZE => window.layout(hwnd),
        reader::READY => window.present(),
        WM_GETMINMAXINFO if lparam != 0 => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            info.ptMinTrackSize.x = window.scale(hwnd, 770);
            info.ptMinTrackSize.y = window.scale(hwnd, 390);
        }
        WM_DPICHANGED => {
            let rect = &*(lparam as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        WM_ERASEBKGND => {
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect);
            let brush = CreateSolidBrush(window.colors().canvas);
            FillRect(wparam as HDC, &rect, brush);
            DeleteObject(brush);
            return 1;
        }
        WM_NOTIFY if lparam != 0 => {
            let header = &*(lparam as *const NMHDR);
            if header.idFrom == TAB_STRIP && header.code == TCN_SELCHANGE {
                let tab = SendMessageW(window.tabs.get(), TCM_GETCURSEL, 0, 0);
                if tab >= 0 {
                    window.select(hwnd, tab as usize);
                }
            }
        }
        WM_DRAWITEM if lparam != 0 => {
            window.draw_button(&*(lparam as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_COMMAND => match (wparam & 0xffff, wparam >> 16) {
            (OPEN, 0) => {
                if let Some(path) = choose_file(hwnd, false) {
                    window.open(hwnd, path);
                }
            }
            (RECENT | SETTINGS, 0) => {
                let command = window.popup(hwnd, wparam & 0xffff);
                match command {
                    LIGHT | DARK => {
                        window.session.borrow_mut().dark = command == DARK;
                        window.apply_theme(hwnd);
                        window.show_mode(hwnd, window.mode.get());
                    }
                    SAVE_AS => window.save(hwnd, true),
                    CLEAR_RECENT => window.session.borrow_mut().recent.clear(),
                    RECENT_FIRST..=211 => {
                        let path = window
                            .session
                            .borrow()
                            .recent
                            .get(command - RECENT_FIRST)
                            .cloned();
                        if let Some(path) = path {
                            window.open(hwnd, path);
                        }
                    }
                    _ => {}
                }
            }
            (LIVE, 0) => window.show_mode(hwnd, Mode::Live),
            (READ, 0) => window.show_mode(hwnd, Mode::Read),
            (SOURCE, 0) => window.show_mode(hwnd, Mode::Source),
            (SPLIT, 0) => window.show_mode(hwnd, Mode::Split),
            (SAVE, 0) => window.save(hwnd, false),
            (EDIT, notification)
                if notification == EN_CHANGE as usize && !window.populating.get() =>
            {
                if !window.document.borrow().dirty {
                    window.document.borrow_mut().dirty = true;
                    window.refresh_tabs(hwnd);
                }
                if window.mode.get() == Mode::Split {
                    KillTimer(hwnd, 1);
                    SetTimer(hwnd, 1, 140, None);
                }
            }
            _ => {}
        },
        WM_TIMER if wparam == 1 => {
            KillTimer(hwnd, 1);
            if window.mode.get() == Mode::Split {
                window.render();
            }
        }
        WM_CLOSE => {
            if window.allow_close(hwnd) {
                if let Err(error) = window.persist() {
                    message(
                        hwnd,
                        &format!("Could not save the session. {error}"),
                        MB_OK | MB_ICONERROR,
                    );
                }
                DestroyWindow(hwnd);
            }
        }
        WM_DESTROY => {
            window.worker.replace(None);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    0
}

struct OleApartment;
impl Drop for OleApartment {
    fn drop(&mut self) {
        unsafe {
            OleUninitialize();
        }
    }
}

pub fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _ole = (unsafe { OleInitialize(null()) } >= 0).then(|| OleApartment);
    let session_path = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|path| path.join("Super MD Native").join("session.json"));
    let session = Session::read(session_path.as_deref());
    let restored = session.paths.clone();
    let active = session.active.clone();
    let font = unsafe {
        CreateFontW(
            -17,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            wide("Segoe UI").as_ptr(),
        )
    };
    let window = Box::new(Window {
        source: Cell::new(null_mut()),
        worker: RefCell::new(None),
        tabs: Cell::new(null_mut()),
        inactive: RefCell::new(Vec::new()),
        active: Cell::new(0),
        session: RefCell::new(session),
        session_path,
        reader: Cell::new(null_mut()),
        buttons: RefCell::new(Vec::new()),
        mode: Cell::new(Mode::Read),
        document: RefCell::new(Document::default()),
        populating: Cell::new(false),
        font,
    });
    unsafe {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES,
        };
        InitCommonControlsEx(&controls);
        if LoadLibraryExW(
            wide("Msftedit.dll").as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .is_null()
        {
            message(
                null_mut(),
                "Windows could not start the Rich Edit control.",
                MB_OK | MB_ICONERROR,
            );
            return;
        }
        let instance = GetModuleHandleW(null());
        let class = wide("SuperMdNativeWindow");
        let registered = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&registered) == 0 {
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Super MD").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1150,
            800,
            null_mut(),
            null_mut(),
            instance,
            (window.as_ref() as *const Window).cast(),
        );
        if hwnd.is_null() {
            return;
        }
        window.refresh_tabs(hwnd);
        for path in restored.into_iter().take(24).filter(|path| path.is_file()) {
            window.open(hwnd, path);
        }
        if let Some(path) = active.filter(|path| path.is_file()) {
            window.open(hwnd, path);
        }
        if let Some(path) = std::env::args_os().nth(1) {
            window.open(hwnd, path.into());
        }
        ShowWindow(hwnd, SW_SHOW);
        let mut event = MSG::default();
        while GetMessageW(&mut event, null_mut(), 0, 0) > 0 {
            if event.message == WM_KEYDOWN && GetKeyState(VK_CONTROL as i32) < 0 {
                let command = match event.wParam {
                    79 => OPEN,
                    83 => SAVE,
                    _ => 0,
                };
                if command != 0 {
                    SendMessageW(hwnd, WM_COMMAND, command, 0);
                    continue;
                }
            }
            if window.edit_key(&event) {
                continue;
            }
            TranslateMessage(&event);
            DispatchMessageW(&event);
        }
        UnregisterClassW(class.as_ptr(), instance);
        DeleteObject(font);
    }
}
