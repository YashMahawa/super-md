use crate::{
    agent, clipboard, editor,
    export::{self, Format},
    icons::{Icon, Icons},
    media, picker, presenter,
    reader::{self, Reader},
    seed,
    session::{Mode, Session},
    storage::{self, OpenNote},
    workspace::Entry,
};
use smd_document::editing::{self, Edit};
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::{Dwm::*, Gdi::*};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, DRAWITEMSTRUCT, EM_CHARFROMPOS, EM_EMPTYUNDOBUFFER,
    EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_LINEINDEX, EM_LINESCROLL, EM_REPLACESEL, EM_SETREADONLY,
    EM_SETRECTNP, EM_SETSEL, EM_UNDO, HTREEITEM, ICC_TAB_CLASSES, ICC_TREEVIEW_CLASSES,
    INITCOMMONCONTROLSEX, NMHDR, NM_DBLCLK, ODS_FOCUS, TCIF_TEXT, TCITEMW, TCM_DELETEALLITEMS,
    TCM_GETCURSEL, TCM_GETITEMW, TCM_INSERTITEMW, TCM_SETCURSEL, TCM_SETPADDING, TCN_SELCHANGE,
    TCS_BUTTONS, TCS_FLATBUTTONS, TCS_OWNERDRAWFIXED, TVE_EXPAND, TVGN_CARET, TVIF_PARAM,
    TVIF_TEXT, TVINSERTSTRUCTW, TVINSERTSTRUCTW_0, TVITEMW, TVI_LAST, TVI_ROOT, TVM_DELETEITEM,
    TVM_EXPAND, TVM_GETITEMW, TVM_GETNEXTITEM, TVM_INSERTITEMW, TVM_SETBKCOLOR, TVM_SETTEXTCOLOR,
    TVS_HASBUTTONS, TVS_HASLINES, TVS_LINESATROOT,
};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_SHIFT};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint,
    RemoveWindowSubclass, SHBrowseForFolderW, SHGetPathFromIDListEx, SetWindowSubclass,
    BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, HDROP,
};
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
const WORKSPACE: usize = 115;
const TREE: usize = 116;
const SEED: usize = 117;
const RESET_SEED: usize = 118;
const TREE_READY: u32 = WM_APP + 2;
const PDF: usize = 119;
const THEMED_PDF: usize = 120;
const OBSIDIAN: usize = 121;
const WORDS: usize = 122;
const REPAIR: usize = 123;
const CLOSE_TAB: usize = 124;
const NEXT_TAB: usize = 125;
const COMMANDS: usize = 126;
const PRESENT_STEPS: usize = 127;
const AGENTS: usize = 128;
const VIEW_MEDIA: usize = 129;
const ZOOM_IN: usize = 130;
const ZOOM_OUT: usize = 131;
const ZOOM_RESET: usize = 132;
const FULLSCREEN: usize = 133;
const EXPORT_MENU: usize = 134;
const UNDO: usize = 135;
const REDO: usize = 136;

const TOOLBAR: &[(usize, &str)] = &[
    (WORKSPACE, "Open folder"),
    (OPEN, "Open note"),
    (SAVE, "Save note"),
    (RECENT, "Recent"),
    (EXPORT_MENU, "Export"),
    (SETTINGS, "Settings"),
    (LIVE, "Live"),
    (SOURCE, "Source"),
    (READ, "Read"),
    (SPLIT, "Split"),
    (ZOOM_OUT, "Zoom out"),
    (ZOOM_RESET, "Reset zoom"),
    (ZOOM_IN, "Zoom in"),
    (FULLSCREEN, "Study fullscreen"),
];
const PALETTE_COMMANDS: &[(usize, &str)] = &[
    (OPEN, "Open note"),
    (WORKSPACE, "Open workspace"),
    (RECENT, "Recent notes"),
    (SAVE, "Save note"),
    (SAVE_AS, "Save note as"),
    (UNDO, "Undo"),
    (REDO, "Redo"),
    (CLOSE_TAB, "Close tab"),
    (READ, "Read mode"),
    (LIVE, "Live mode"),
    (SOURCE, "Source mode"),
    (SPLIT, "Split mode"),
    (LIGHT, "Light theme"),
    (DARK, "Dark theme"),
    (SEED, "Custom seed colour"),
    (WORDS, "Word count"),
    (PRESENT_STEPS, "Present steps"),
    (VIEW_MEDIA, "View note media"),
    (ZOOM_IN, "Zoom in"),
    (ZOOM_OUT, "Zoom out"),
    (ZOOM_RESET, "Reset zoom"),
    (FULLSCREEN, "Toggle study fullscreen"),
    (AGENTS, "AI agents"),
    (REPAIR, "Repair LaTeX"),
    (PDF, "Export PDF"),
    (THEMED_PDF, "Export light Material PDF"),
    (OBSIDIAN, "Export Obsidian ZIP"),
];
const INSERTIONS: &[(&str, &str, Option<(usize, usize)>)] = &[
    ("Heading", "## Heading", Some((3, 10))),
    ("Task list", "- [ ] Task", Some((6, 10))),
    ("Callout", "> [!note] Note\n> Details", Some((17, 24))),
    ("Display equation", "$$\nx^2\n$$", Some((3, 6))),
    ("Code block", "```\ncode\n```", Some((4, 8))),
    ("Mermaid diagram", "```mermaid\nflowchart LR\n  A --> B\n```", None),
    ("Table", "| A | B |\n|---|---|\n|   |   |", None),
    ("Step cards", "```smd-steps\n# Steps\n## First step\nDescribe the first step.\n## Second step\nDescribe the second step.\n```", None),
    ("Horizontal rule", "---", None),
];
const EXPORT_DONE: u32 = WM_APP + 3;
const RECENT_FIRST: usize = 200;
const EDIT: usize = 110;
const RENDERED: usize = 111;
const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;
const EM_GETTEXTEX: u32 = WM_USER + 94;
const EM_GETTEXTLENGTHEX: u32 = WM_USER + 95;
const GTL_PRECISE: u32 = 2;
const GTL_NUMBYTES: u32 = 16;
const UTF16_CODE_PAGE: u32 = 1200;
const EM_SETEVENTMASK: u32 = WM_USER + 69;
const EM_STREAMIN: u32 = WM_USER + 73;
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const EM_SETCHARFORMAT: u32 = WM_USER + 68;
const EM_SETTEXTMODE: u32 = WM_USER + 89;
const EM_REDO: u32 = WM_USER + 84;
const TM_PLAINTEXT: usize = 1;
const TM_MULTILEVELUNDO: usize = 8;
const SCF_ALL: usize = 4;
const EM_EXLINEFROMCHAR: u32 = WM_USER + 54;
const EM_SETZOOM: u32 = WM_USER + 225;
const CFM_FACE: u32 = 0x2000_0000;
const CFM_SIZE: u32 = 0x8000_0000;
const CFM_COLOR: u32 = 0x4000_0000;
const ENM_CHANGE: isize = 1;
const SF_RTF: usize = 2;
#[derive(Clone, Copy)]
struct Palette {
    canvas: u32,
    tabs: u32,
    surface: u32,
    text: u32,
    accent: u32,
    on_accent: u32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            canvas: rgb(28, 26, 32),
            tabs: rgb(25, 23, 29),
            surface: rgb(44, 41, 50),
            text: rgb(232, 226, 239),
            accent: rgb(211, 188, 255),
            on_accent: rgb(55, 33, 93),
        }
    } else {
        Palette {
            canvas: rgb(250, 247, 253),
            tabs: rgb(245, 239, 251),
            surface: rgb(238, 231, 247),
            text: rgb(30, 26, 39),
            accent: rgb(102, 71, 156),
            on_accent: rgb(255, 255, 255),
        }
    }
}

fn from_rgb(value: u32) -> u32 {
    rgb(value >> 16, (value >> 8) & 255, value & 255)
}

const fn rgb(red: u32, green: u32, blue: u32) -> u32 {
    red | green << 8 | blue << 16
}

#[derive(Default)]
struct Document {
    file: Option<OpenNote>,
    draft: Option<String>,
    dirty: bool,
    mode: Mode,
    reader_anchor: isize,
    source_anchor: isize,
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
    source_loaded: Cell<bool>,
    worker: RefCell<Option<Reader>>,
    tabs: Cell<HWND>,
    tree: Cell<HWND>,
    tree_paths: RefCell<Vec<PathBuf>>,
    scan_revision: Arc<AtomicUsize>,
    scanned_workspace: Arc<Mutex<Option<Entry>>>,
    inactive: RefCell<Vec<Document>>,
    active: Cell<usize>,
    session: RefCell<Session>,
    session_path: Option<PathBuf>,
    reader: Cell<HWND>,
    reader_ready: Cell<bool>,
    zoom: Cell<usize>,
    fullscreen: Cell<Option<WINDOWPLACEMENT>>,
    buttons: RefCell<Vec<HWND>>,
    icons: OnceCell<Option<RefCell<Icons>>>,
    mode: Cell<Mode>,
    document: RefCell<Document>,
    palette: Cell<Palette>,
    exporting: Cell<bool>,
    cloud: RefCell<Option<agent::Cloud>>,
    export_result: Arc<Mutex<Option<anyhow::Result<()>>>>,
    custom_colors: RefCell<[u32; 16]>,
    populating: Cell<bool>,
    font: HFONT,
}

impl Window {
    unsafe fn add_controls(&self, parent: HWND, instance: HINSTANCE) -> bool {
        for &(id, name) in TOOLBAR {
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
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_CLIPSIBLINGS
                | TCS_OWNERDRAWFIXED
                | TCS_BUTTONS
                | TCS_FLATBUTTONS,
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
        let tree = CreateWindowExW(
            0,
            wide("SysTreeView32").as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT,
            0,
            0,
            0,
            0,
            parent,
            TREE as HMENU,
            instance,
            null(),
        );
        if tree.is_null() {
            return false;
        }
        self.tree.set(tree);
        SendMessageW(tree, WM_SETFONT, self.font as usize, 1);
        self.tabs.set(tabs);
        SetWindowSubclass(tabs, Some(tabs_proc), 1, (self as *const Window) as usize);
        SendMessageW(tabs, WM_SETFONT, self.font as usize, 1);
        let padding = (self.scale(parent, 6) << 16) | self.scale(parent, 18);
        SendMessageW(tabs, TCM_SETPADDING, 0, padding as isize);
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
            if id == EDIT {
                // The text mode must be selected before setting a font or
                // making any other change to the control.
                if SendMessageW(widget, EM_SETTEXTMODE, TM_PLAINTEXT | TM_MULTILEVELUNDO, 0) != 0 {
                    return false;
                }
            }
            SendMessageW(widget, WM_SETFONT, self.font as usize, 1);
        }
        SetWindowSubclass(
            self.source.get(),
            Some(edit_proc),
            1,
            (self as *const Window) as usize,
        );
        DragAcceptFiles(self.source.get(), 1);
        SendMessageW(self.source.get(), EM_SETEVENTMASK, 0, ENM_CHANGE);
        for edit in [self.source.get(), self.reader.get()] {
            SendMessageW(edit, EM_EXLIMITTEXT, 0, i32::MAX as isize);
        }
        self.apply_zoom();
        self.worker.replace(Some(Reader::new(parent as usize)));
        self.apply_theme(parent);
        true
    }

    unsafe fn layout(&self, parent: HWND) {
        let mut client = RECT::default();
        GetClientRect(parent, &mut client);
        let width = client.right.max(0);
        let fullscreen = self.fullscreen.get().is_some();
        let top = if fullscreen { 0 } else { self.scale(parent, 160) };
        let height = (client.bottom - top).max(0);
        let chrome_visibility = if fullscreen { SW_HIDE } else { SW_SHOWNA };
        MoveWindow(
            self.tabs.get(), self.scale(parent, 16), self.scale(parent, 46),
            (width - self.scale(parent, 32)).max(0), self.scale(parent, 46), 1,
        );
        ShowWindow(self.tabs.get(), chrome_visibility);
        for (&(id, _), &button) in TOOLBAR.iter().zip(self.buttons.borrow().iter()) {
            let (left, y, w, from_right) = match id {
                WORKSPACE => (16, 3, 100, false),
                OPEN => (122, 3, 94, false),
                SAVE => (222, 3, 96, false),
                RECENT => (324, 3, 78, false),
                EXPORT_MENU => (182, 3, 86, true),
                SETTINGS => (90, 3, 74, true),
                LIVE => (15, 108, 65, false),
                SOURCE => (80, 108, 82, false),
                READ => (162, 108, 66, false),
                SPLIT => (228, 108, 66, false),
                ZOOM_OUT => (267, 108, 38, true),
                ZOOM_RESET => (224, 108, 68, true),
                ZOOM_IN => (151, 108, 38, true),
                FULLSCREEN => (108, 108, 92, true),
                _ => continue,
            };
            let x = self.scale(parent, left);
            MoveWindow(
                button, if from_right { width - x } else { x }, self.scale(parent, y),
                self.scale(parent, w), self.scale(parent, 38), 1,
            );
            ShowWindow(button, chrome_visibility);
        }
        let anchors = [
            (self.source.get(), visible_character(self.source.get())),
            (self.reader.get(), visible_character(self.reader.get())),
        ];
        let mode = self.mode.get();
        let show_tree = !fullscreen && self.session.borrow().workspace.is_some();
        let margin = self.scale(parent, 12);
        let sidebar = if show_tree {
            self.scale(parent, 213)
        } else {
            0
        };
        MoveWindow(
            self.tree.get(),
            margin,
            top,
            sidebar.saturating_sub(margin * 2),
            height,
            1,
        );
        ShowWindow(self.tree.get(), if show_tree { SW_SHOW } else { SW_HIDE });
        let section = (width - sidebar).max(0);
        let gutter = self.scale(parent, 16);
        let divider = (section / 2 - gutter).max(0);
        let (rx, rw) = if mode == Mode::Split {
            (sidebar + divider + gutter * 2, divider)
        } else {
            (sidebar, section)
        };
        let source_width = if mode == Mode::Split { divider } else { section };
        MoveWindow(self.source.get(), sidebar, top, source_width, height, 1);
        MoveWindow(self.reader.get(), rx, top, rw, height, 1);
        for (edit, code) in [
            (self.source.get(), mode != Mode::Live),
            (self.reader.get(), false),
        ] {
            let mut rect = RECT::default();
            GetClientRect(edit, &mut rect);
            let width = rect.right;
            let side = if code {
                self.scale(parent, 24)
            } else {
                // GTK uses 90% of the pane after reserving a 48 px gutter.
                let column = ((width - self.scale(parent, 48)) * 9 + 5) / 10;
                ((width - column.max(self.scale(parent, 240))) / 2).max(self.scale(parent, 8))
            }
            .min((width - 1).max(0) / 2);
            rect.left = side;
            rect.right -= side;
            rect.top = self.scale(parent, if code { 24 } else { 22 }).min(rect.bottom);
            SendMessageW(edit, EM_SETRECTNP, 0, (&rect as *const RECT) as isize);
        }
        ShowWindow(
            self.source.get(),
            if mode == Mode::Read { SW_HIDE } else { SW_SHOW },
        );
        ShowWindow(
            self.reader.get(),
            if !self.reader_ready.get() || matches!(mode, Mode::Live | Mode::Source) {
                SW_HIDE
            } else {
                SW_SHOW
            },
        );
        for (edit, anchor) in anchors {
            if visible_character(edit) != anchor {
                restore_character(edit, anchor);
            }
        }
    }

    unsafe fn draw_tab(&self, item: &DRAWITEMSTRUCT) {
        let mut buffer = [0u16; 512];
        let request = TCITEMW {
            mask: TCIF_TEXT,
            pszText: buffer.as_mut_ptr(),
            cchTextMax: buffer.len() as i32,
            ..Default::default()
        };
        SendMessageW(
            item.hwndItem,
            TCM_GETITEMW,
            item.itemID as usize,
            (&request as *const TCITEMW) as isize,
        );
        let selected = item.itemID as usize == self.active.get();
        let colors = self.colors();
        let background = CreateSolidBrush(colors.tabs);
        FillRect(item.hDC, &item.rcItem, background);
        DeleteObject(background);
        let mut rect = item.rcItem;
        if selected {
            let brush = CreateSolidBrush(colors.surface);
            let old_brush = SelectObject(item.hDC, brush);
            let old_pen = SelectObject(item.hDC, GetStockObject(NULL_PEN));
            let radius = rect.bottom - rect.top;
            RoundRect(
                item.hDC,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                radius,
                radius,
            );
            SelectObject(item.hDC, old_pen);
            SelectObject(item.hDC, old_brush);
            DeleteObject(brush);
        }
        let padding = self.scale(item.hwndItem, 10);
        rect.left += padding;
        rect.right -= padding;
        let old_font = SelectObject(item.hDC, self.font);
        SetBkMode(item.hDC, TRANSPARENT as i32);
        SetTextColor(item.hDC, colors.text);
        DrawTextW(
            item.hDC,
            buffer.as_ptr(),
            -1,
            &mut rect,
            DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX | DT_VCENTER | DT_SINGLELINE,
        );
        if item.itemState & ODS_FOCUS != 0 {
            DrawFocusRect(item.hDC, &item.rcItem);
        }
        SelectObject(item.hDC, old_font);
    }

    unsafe fn draw_button(&self, item: &DRAWITEMSTRUCT) {
        let id = item.CtlID as usize;
        let zoom;
        let label = match id {
            ZOOM_OUT => "−",
            ZOOM_IN => "+",
            ZOOM_RESET => {
                zoom = format!("{}%", self.zoom.get());
                &zoom
            }
            FULLSCREEN => "Fullscreen",
            _ => {
                let Some(&(_, name)) = TOOLBAR.iter().find(|&&(command, _)| command == id) else {
                    return;
                };
                name
            }
        };
        let active = matches!(
            (id, self.mode.get()),
            (READ, Mode::Read) | (LIVE, Mode::Live) | (SOURCE, Mode::Source) | (SPLIT, Mode::Split)
        );
        let colors = self.colors();
        let background = CreateSolidBrush(colors.canvas);
        FillRect(item.hDC, &item.rcItem, background);
        DeleteObject(background);
        let prominent = active || id == EXPORT_MENU;
        let color = if prominent {
            colors.accent
        } else if matches!(id, ZOOM_IN | ZOOM_OUT | ZOOM_RESET | FULLSCREEN)
            || item.itemState & ODS_FOCUS != 0
        {
            colors.surface
        } else {
            colors.canvas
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
        let ink = if prominent { colors.on_accent } else { colors.text };
        SetTextColor(item.hDC, ink);
        let icon = match id {
            WORKSPACE => Some(Icon::OpenFolder),
            OPEN => Some(Icon::OpenNote),
            SAVE => Some(Icon::Save),
            SETTINGS => Some(Icon::Settings),
            EXPORT_MENU => Some(Icon::Export),
            FULLSCREEN => Some(Icon::Fullscreen),
            _ => None,
        };
        let label_with_icon = matches!(id, OPEN | EXPORT_MENU);
        let wide_label = wide(label);
        let painted_icon = icon.is_some_and(|icon| {
            let size = self.scale(item.hwndItem, 22);
            let gap = self.scale(item.hwndItem, 6);
            let left = if label_with_icon {
                let mut text_size = SIZE::default();
                GetTextExtentPoint32W(
                    item.hDC, wide_label.as_ptr(), wide_label.len() as i32 - 1, &mut text_size,
                );
                (rect.left + rect.right - size - gap - text_size.cx) / 2
            } else {
                (rect.left + rect.right - size) / 2
            };
            let top = (rect.top + rect.bottom - size) / 2;
            let icons = self.icons.get_or_init(|| Icons::new().map(RefCell::new));
            let Some(icons) = icons else { return false };
            if icons.borrow_mut().draw(icon, item.hDC, left, top, size, ink, color).is_none() {
                return false;
            }
            rect.left = left + size + gap;
            true
        });
        if !painted_icon || label_with_icon {
            let alignment = if painted_icon { DT_LEFT } else { DT_CENTER };
            DrawTextW(
                item.hDC,
                wide_label.as_ptr(),
                -1,
                &mut rect,
                alignment | DT_VCENTER | DT_SINGLELINE,
            );
        }
        if item.itemState & ODS_FOCUS != 0 {
            rect = item.rcItem;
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
        self.palette.get()
    }

    unsafe fn scale(&self, hwnd: HWND, value: i32) -> i32 {
        value * (GetDpiForWindow(hwnd).max(96) as i32) / 96
    }

    unsafe fn apply_theme(&self, hwnd: HWND) {
        let session = self.session.borrow();
        let fullscreen = self.fullscreen.get().is_some();
        let dark = i32::from(fullscreen || session.dark);
        let mut contrast = HIGHCONTRASTW {
            cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let high_contrast = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&mut contrast as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0
            && contrast.dwFlags & HCF_HIGHCONTRASTON != 0;
        let scheme = match (fullscreen, session.seed) {
            (true, _) => Palette {
                canvas: from_rgb(0x080808),
                tabs: from_rgb(0x0c0c0c),
                surface: from_rgb(0x1c1c1c),
                text: from_rgb(0xe5e5e5),
                accent: from_rgb(0xd4d4d4),
                on_accent: from_rgb(0x151515),
            },
            (false, Some(seed_rgb)) => {
                let scheme = seed::colors(seed_rgb, session.dark);
                Palette {
                    canvas: from_rgb(scheme.surface),
                    tabs: from_rgb(seed::mix(scheme.surface, scheme.surface_low, 0.45)),
                    surface: from_rgb(scheme.surface_high),
                    text: from_rgb(scheme.on_surface),
                    accent: from_rgb(scheme.primary),
                    on_accent: from_rgb(scheme.on_primary),
                }
            }
            (false, None) => palette(session.dark),
        };
        self.palette.set(if high_contrast {
            Palette {
                canvas: GetSysColor(COLOR_WINDOW),
                tabs: GetSysColor(COLOR_WINDOW),
                surface: GetSysColor(COLOR_BTNFACE),
                text: GetSysColor(COLOR_WINDOWTEXT),
                accent: GetSysColor(COLOR_HIGHLIGHT),
                on_accent: GetSysColor(COLOR_HIGHLIGHTTEXT),
            }
        } else {
            scheme
        });
        drop(session);
        let mica = if high_contrast || fullscreen {
            DWMSBT_NONE
        } else {
            DWMSBT_MAINWINDOW
        };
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
        SendMessageW(self.tree.get(), TVM_SETBKCOLOR, 0, colors.canvas as isize);
        SendMessageW(self.tree.get(), TVM_SETTEXTCOLOR, 0, colors.text as isize);
        for edit in [self.source.get(), self.reader.get()] {
            SendMessageW(edit, EM_SETBKGNDCOLOR, 0, colors.canvas as isize);
        }
        self.style_editor(self.mode.get());
        InvalidateRect(hwnd, null(), 1);
        InvalidateRect(self.tabs.get(), null(), 1);
        for &button in self.buttons.borrow().iter() {
            InvalidateRect(button, null(), 1);
        }
    }

    unsafe fn refresh_workspace(&self, hwnd: HWND) {
        let Some(root) = self.session.borrow().workspace.clone() else {
            return;
        };
        let generation = self.scan_revision.fetch_add(1, Ordering::AcqRel) + 1;
        self.scanned_workspace.lock().unwrap().take();
        let revision = self.scan_revision.clone();
        let result = self.scanned_workspace.clone();
        let hwnd = hwnd as usize;
        std::thread::spawn(move || {
            let obsolete = || revision.load(Ordering::Acquire) != generation;
            let scanned = Entry::scan(root, obsolete);
            let mut result = result.lock().unwrap();
            if !obsolete() {
                *result = Some(scanned);
                PostMessageW(hwnd as HWND, TREE_READY, 0, 0);
            }
        });
    }

    unsafe fn show_workspace(&self) {
        let Some(root) = self.scanned_workspace.lock().unwrap().take() else {
            return;
        };
        let tree = self.tree.get();
        SendMessageW(tree, WM_SETREDRAW, 0, 0);
        SendMessageW(tree, TVM_DELETEITEM, 0, TVI_ROOT as isize);
        let mut paths = self.tree_paths.borrow_mut();
        paths.clear();
        let mut budget = 2_000;
        let item = add_tree_item(tree, TVI_ROOT, &root, 0, &mut paths, &mut budget);
        SendMessageW(tree, TVM_EXPAND, TVE_EXPAND as usize, item as isize);
        SendMessageW(tree, WM_SETREDRAW, 1, 0);
        InvalidateRect(tree, null(), 1);
    }

    unsafe fn open_tree_note(&self, parent: HWND) {
        let tree = self.tree.get();
        let selected = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0);
        if selected == 0 {
            return;
        }
        let mut item = TVITEMW {
            mask: TVIF_PARAM,
            hItem: selected as HTREEITEM,
            ..Default::default()
        };
        if SendMessageW(tree, TVM_GETITEMW, 0, (&mut item as *mut TVITEMW) as isize) != 0
            && item.lParam > 0
        {
            let path = self
                .tree_paths
                .borrow()
                .get(item.lParam as usize - 1)
                .cloned();
            if let Some(path) = path {
                self.open(parent, path);
            }
        }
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

    unsafe fn quick_switcher(&self, parent: HWND) {
        let session = self.session.borrow();
        let mut seen = std::collections::HashSet::new();
        let notes: Vec<_> = self
            .document_paths()
            .into_iter()
            .chain(session.recent.iter().cloned())
            .chain(self.tree_paths.borrow().iter().cloned())
            .filter(|path| seen.insert(path.clone()))
            .collect();
        let names: Vec<_> = notes.iter().map(|path| {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            let folder = path.parent().unwrap_or(Path::new(""));
            let folder = session.workspace.as_deref()
                .and_then(|root| folder.strip_prefix(root).ok()).unwrap_or(folder);
            if folder.as_os_str().is_empty() {
                name.into_owned()
            } else {
                format!("{name}   {}", folder.display())
            }
        }).collect();
        drop(session);
        let labels: Vec<_> = names.iter().map(String::as_str)
            .chain(PALETTE_COMMANDS.iter().map(|entry| entry.1)).collect();
        let colors = self.colors();
        if let Some(selected) =
            picker::quick_switcher(parent, &labels, notes.len(), colors.canvas, colors.text)
        {
            if let Some(path) = notes.get(selected) {
                self.open(parent, path.clone());
            } else if let Some(&(command, _)) = PALETTE_COMMANDS.get(selected - notes.len()) {
                SendMessageW(parent, WM_COMMAND, command, 0);
            }
        }
    }

    fn persist(&self) -> anyhow::Result<()> {
        let Some(path) = self.session_path.as_deref() else {
            return Ok(());
        };
        let mut session = self.session.borrow_mut();
        session.paths = self.document_paths();
        let active = self.document.borrow();
        session.active = active.path().map(Path::to_owned);
        session.modes = self
            .inactive
            .borrow()
            .iter()
            .filter_map(|note| Some((note.path()?.to_owned(), note.mode)))
            .chain(active.path().map(|path| (path.to_owned(), self.mode.get())))
            .collect();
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
        let draft = self.document.borrow().dirty.then(|| self.source_text());
        let mut document = self.document.borrow_mut();
        if let Some(draft) = draft {
            document.draft = Some(draft);
        }
        if self.reader_ready.get() {
            document.reader_anchor = visible_character(self.reader.get());
        }
        if self.source_loaded.get() {
            document.source_anchor = visible_character(self.source.get());
        }
        document.mode = self.mode.get();
    }

    unsafe fn activate(&self, parent: HWND) {
        let mode = self.document.borrow().mode;
        if self.source_loaded.replace(false) {
            self.set_editor_text(windows_sys::w!(""));
        }
        self.reader_ready.set(false);
        ShowWindow(self.reader.get(), SW_HIDE);
        SetWindowTextW(self.reader.get(), windows_sys::w!(""));
        self.show_mode(parent, mode);
        self.refresh_tabs(parent);
    }

    unsafe fn set_editor_text(&self, text: *const u16) {
        self.populating.set(true);
        let source = self.source.get();
        SendMessageW(source, EM_SETSEL, 0, -1);
        SendMessageW(source, EM_REPLACESEL, 0, text as isize);
        SendMessageW(source, EM_SETSEL, 0, 0);
        SendMessageW(source, EM_EMPTYUNDOBUFFER, 0, 0);
        self.populating.set(false);
    }

    unsafe fn load_editor(&self) {
        if !self.source_loaded.get() {
            let text = wide(self.document.borrow().text());
            self.set_editor_text(text.as_ptr());
            self.source_loaded.set(true);
            restore_character(self.source.get(), self.document.borrow().source_anchor);
        }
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

    unsafe fn close_tab(&self, parent: HWND) {
        if self.document.borrow().dirty
            && message(
                parent,
                "Close this tab and discard its unsaved edits?",
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) != IDYES
        {
            return;
        }
        let mut inactive = self.inactive.borrow_mut();
        let (index, next) = if inactive.is_empty() {
            (0, Document::default())
        } else {
            let index = self.active.get().min(inactive.len() - 1);
            (index, inactive.remove(index))
        };
        self.active.set(index);
        self.document.replace(next);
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
        let mode = self
            .session
            .borrow()
            .modes
            .get(&file.path)
            .copied()
            .unwrap_or_default();
        let old = self.document.replace(Document {
            mode,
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

    unsafe fn choose_seed(&self, parent: HWND) {
        let rgb = self.session.borrow().seed.unwrap_or(0x7255a5);
        let mut swatches = *self.custom_colors.borrow();
        let mut request = CHOOSECOLORW {
            lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: parent,
            rgbResult: from_rgb(rgb),
            lpCustColors: swatches.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN,
            ..std::mem::zeroed()
        };
        if ChooseColorW(&mut request) != 0 {
            self.custom_colors.replace(swatches);
            self.session.borrow_mut().seed = Some(from_rgb(request.rgbResult));
            self.apply_theme(parent);
            self.show_mode(parent, self.mode.get());
        }
    }

    unsafe fn agents(&self, parent: HWND) {
        let running = self
            .cloud
            .borrow_mut()
            .as_mut()
            .is_some_and(agent::Cloud::running);
        if !running {
            self.cloud.replace(None);
        }
        let menu = [
            "Copy local MCP configuration",
            "Export agent skill ZIP",
            if running {
                "Copy cloud connector URL"
            } else {
                "Start cloud MCP"
            },
            "Stop cloud MCP",
        ];
        let choices = if running { &menu[..] } else { &menu[..3] };
        let Some(action) = picker::choose(parent, "AI agents", "", choices) else {
            return;
        };
        if action == 3 {
            self.cloud.replace(None);
            return;
        }
        if action == 2 && running {
            let url = self
                .cloud
                .borrow()
                .as_ref()
                .and_then(agent::Cloud::connector_url);
            match url {
                Some(url) if clipboard::write_text(parent, &url) => {
                    message(
                        parent,
                        "Connector URL copied. It includes your access token.",
                        MB_OK,
                    );
                }
                Some(_) => {
                    message(
                        parent,
                        "Could not open the clipboard.",
                        MB_OK | MB_ICONERROR,
                    );
                }
                None => {
                    message(
                        parent,
                        "The tunnel is starting. Open AI agents again to copy its URL.",
                        MB_OK,
                    );
                }
            }
            return;
        }
        if action == 1 {
            let Some(path) = file_dialog(parent, true, "Super MD skill ZIP\0*.zip\0\0", "zip")
            else {
                return;
            };
            let contents = include_bytes!(concat!(env!("OUT_DIR"), "/super-md-skill.zip"));
            match storage::write_atomic(&path, contents, None, false) {
                Ok(()) => {
                    message(parent, "Agent skill ZIP saved.", MB_OK);
                }
                Err(error) => {
                    message(
                        parent,
                        &format!("Could not export the skill. {error:#}"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            return;
        }
        let Some(root) = self.session.borrow().workspace.clone() else {
            message(
                parent,
                "Choose the workspace folder the MCP client should be allowed to use.",
                MB_OK,
            );
            return;
        };
        let Some(runtime) = agent::runtime() else {
            message(
                parent,
                "The shared Super MD agent CLI is missing beside this app.",
                MB_OK | MB_ICONERROR,
            );
            return;
        };
        if action == 2 {
            let text = format!("Start a temporary Cloudflare tunnel for {}? Anyone with the connector URL can access notes in this workspace.", root.display());
            if message(parent, &text, MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION) != IDYES {
                return;
            }
            match agent::Cloud::start(&runtime, &root) {
                Ok(cloud) => {
                    self.cloud.replace(Some(cloud));
                    message(
                        parent,
                        "Cloud MCP is starting. Reopen AI agents to copy its connector URL.",
                        MB_OK,
                    );
                }
                Err(error) => {
                    message(
                        parent,
                        &format!("Could not start cloud MCP. {error}"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            return;
        }
        let config = serde_json::json!({ "mcpServers": { "super-md": {
            "command": runtime, "args": ["mcp", "--root", root.to_string_lossy().as_ref()]
        }}});
        let config = serde_json::to_string_pretty(&config).expect("a JSON object is serializable");
        if clipboard::write_text(parent, &config) {
            message(parent, "Local MCP configuration copied.", MB_OK);
        } else {
            message(
                parent,
                "Could not open the clipboard.",
                MB_OK | MB_ICONERROR,
            );
        }
    }

    unsafe fn begin_export(&self, hwnd: HWND, command: usize) {
        if self.exporting.get() {
            message(hwnd, "An export is already in progress.", MB_OK);
            return;
        }
        let path = {
            let doc = self.document.borrow();
            if doc.dirty {
                None
            } else {
                doc.path().map(Path::to_owned)
            }
        };
        let Some(path) = path else {
            message(hwnd, "Save the note before exporting.", MB_OK);
            return;
        };
        let format = match command {
            OBSIDIAN => Format::Obsidian,
            THEMED_PDF => {
                let rgb = from_rgb(self.colors().accent);
                let [_, r, g, b] = rgb.to_be_bytes();
                let luminance =
                    0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
                let scale = (0.45 * 255.0 / luminance.max(1.0)).min(1.0);
                let [r, g, b] = [r, g, b].map(|byte| (scale * f64::from(byte)).round() as u8);
                Format::Pdf {
                    light_accent: Some(format!("#{r:02x}{g:02x}{b:02x}")),
                }
            }
            _ => Format::Pdf { light_accent: None },
        };
        let suffix = format.extension();
        let filter = if suffix == "pdf" {
            "PDF document\0*.pdf\0\0"
        } else {
            "Obsidian ZIP\0*.zip\0\0"
        };
        let Some(output) = file_dialog(hwnd, true, filter, suffix) else {
            return;
        };
        self.exporting.set(true);
        let result = self.export_result.clone();
        let hwnd = hwnd as usize;
        std::thread::spawn(move || {
            let exported = export::run(path, output, format);
            result.lock().unwrap().replace(exported);
            PostMessageW(hwnd as HWND, EXPORT_DONE, 0, 0);
        });
    }

    unsafe fn finish_export(&self, hwnd: HWND) {
        let result = self.export_result.lock().unwrap().take();
        self.exporting.set(false);
        match result {
            Some(Ok(())) => {
                message(hwnd, "Export saved.", MB_OK | MB_ICONINFORMATION);
            }
            Some(Err(error)) => {
                message(hwnd, &format!("{error:#}"), MB_OK | MB_ICONERROR);
            }
            None => {}
        }
    }

    unsafe fn repair_math(&self, hwnd: HWND) {
        use smd_document::repair;
        let text = self.source_text();
        let changes = repair::suggest_repairs(&text);
        if changes.is_empty() {
            message(hwnd, "No LaTeX repairs found.", MB_OK);
            return;
        }
        let colors = self.colors();
        if let Some(chosen) = crate::repair::choose(hwnd, &text, &changes, colors.canvas, colors.text) {
            if self.source_text() != text {
                message(hwnd, "The note changed. Open the review again to see current repairs.", MB_OK);
                return;
            }
            let repaired = repair::apply_repairs(&text, &chosen);
            let selection = self.selection(&text);
            let caret = selection.0.min(repaired.chars().count());
            self.apply_edit(
                &text,
                Edit {
                    start: 0,
                    end: text.chars().count(),
                    text: repaired,
                    select: (caret, caret),
                },
            );
            if self.mode.get() == Mode::Read {
                self.render();
            }
        }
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
        } else if anchor == EXPORT_MENU {
            for (id, title) in [
                (PDF, "Export PDF…"),
                (THEMED_PDF, "Export light Material PDF…"),
                (OBSIDIAN, "Export Obsidian ZIP…"),
            ] {
                AppendMenuW(menu, MF_STRING, id, wide(title).as_ptr());
            }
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
            AppendMenuW(menu, MF_STRING, SEED, wide("Custom seed colour…").as_ptr());
            AppendMenuW(
                menu,
                MF_STRING,
                RESET_SEED,
                wide("Reset seed colour").as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, SAVE_AS, wide("Save as…").as_ptr());
            for (id, title) in [
                (WORDS, "Word count"),
                (PRESENT_STEPS, "Present steps…"),
                (AGENTS, "AI agents…"),
                (REPAIR, "Repair LaTeX…"),
            ] {
                AppendMenuW(menu, MF_STRING, id, wide(title).as_ptr());
            }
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
        if !self.source_loaded.get() {
            return self
                .document
                .borrow()
                .text()
                .replace("\r\n", "\n")
                .replace('\r', "\n");
        }
        let edit = self.source.get();
        let options = TextLength {
            flags: GTL_PRECISE | GTL_NUMBYTES,
            code_page: UTF16_CODE_PAGE,
        };
        let size = SendMessageW(
            edit,
            EM_GETTEXTLENGTHEX,
            (&options as *const TextLength) as usize,
            0,
        );
        let mut buffer = vec![0u16; size.max(0) as usize / 2 + 1];
        let request = GetText {
            capacity_bytes: (buffer.len() * 2) as u32,
            flags: 0,
            code_page: UTF16_CODE_PAGE,
            default_char: null(),
            used_default_char: null_mut(),
        };
        let read = SendMessageW(
            edit,
            EM_GETTEXTEX,
            (&request as *const GetText) as usize,
            buffer.as_mut_ptr() as isize,
        );
        let read = (read.max(0) as usize).min(buffer.len().saturating_sub(1));
        String::from_utf16_lossy(&buffer[..read])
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
        self.load_editor();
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

    unsafe fn insert_image(&self, bytes: &[u8], name_hint: &str) {
        let parent = GetParent(self.source.get());
        let result = self
            .document
            .borrow_mut()
            .file
            .as_mut()
            .map(|note| note.insert_asset(bytes, name_hint));
        let Some(result) = result else {
            message(parent, "Save this note before adding images.", MB_OK);
            return;
        };
        match result {
            Ok(target) => {
                let text = self.source_text();
                let (start, end) = self.selection(&text);
                let replacement = format!("![Image]({target})");
                let caret = start + replacement.chars().count();
                self.apply_edit(
                    &text,
                    Edit {
                        start,
                        end,
                        text: replacement,
                        select: (caret, caret),
                    },
                );
            }
            Err(error) => {
                message(parent, &format!("{error:#}"), MB_OK | MB_ICONERROR);
            }
        }
    }

    unsafe fn drop_image(&self, drop: HDROP) {
        let mut point = POINT::default();
        let client = DragQueryPoint(drop, &mut point) != 0;
        let units = DragQueryFileW(drop, 0, null_mut(), 0);
        let mut path = vec![0u16; units as usize + 1];
        let read = DragQueryFileW(drop, 0, path.as_mut_ptr(), units + 1);
        DragFinish(drop);
        if read == 0 {
            return;
        }
        let path = PathBuf::from(OsString::from_wide(&path[..read as usize]));
        let read_image = || -> std::io::Result<Vec<u8>> {
            use std::io::Read;
            let file = std::fs::File::open(&path)?;
            if !file.metadata()?.is_file() {
                return Err(std::io::Error::other("Drop an image file."));
            }
            let mut bytes = Vec::new();
            file.take((smd_portable::MAX_IMAGE + 1) as u64)
                .read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let bytes = match read_image() {
            Ok(bytes) => bytes,
            Err(error) => {
                message(
                    GetParent(self.source.get()),
                    &format!("Could not read image. {error}"),
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
        };
        if client {
            let editor = self.source.get();
            let offset = SendMessageW(editor, EM_CHARFROMPOS, 0, (&point as *const POINT) as isize);
            if offset >= 0 {
                SendMessageW(editor, EM_SETSEL, offset as usize, offset);
            }
        }
        self.insert_image(
            &bytes,
            path.file_name().and_then(OsStr::to_str).unwrap_or("image"),
        );
    }

    unsafe fn paste(&self) -> bool {
        let Some(contents) = clipboard::read(self.source.get()) else {
            return false;
        };
        if let Some(bytes) = contents.png.as_deref() {
            self.insert_image(bytes, "image.png");
            return true;
        }

        let text = self.source_text();
        let (start, end) = self.selection(&text);
        let selected: String = text.chars().skip(start).take(end - start).collect();
        let before: String = text.chars().take(start).collect();
        let plain = contents
            .text
            .map(|text| text.replace("\r\n", "\n").replace('\r', "\n"));
        let replacement = plain
            .as_deref()
            .and_then(|plain| editing::paste_text(plain, &selected, &before, true))
            .or_else(|| {
                (!editing::in_code(&before))
                    .then_some(contents.html)
                    .flatten()
                    .map(|html| editing::html_to_markdown(&html))
                    .filter(|text| !text.is_empty())
            })
            .or(plain);
        if let Some(replacement) = replacement {
            let caret = start + replacement.chars().count();
            self.apply_edit(
                &text,
                Edit {
                    start,
                    end,
                    text: replacement,
                    select: (caret, caret),
                },
            );
        }
        true
    }

    fn wiki_candidates(&self) -> Vec<(String, PathBuf)> {
        let session = self.session.borrow();
        let workspace = session.workspace.as_deref();
        let doc = self.document.borrow();
        let parent = doc.path().and_then(Path::parent);
        let nearby = parent
            .and_then(|path| std::fs::read_dir(path).ok())
            .into_iter()
            .flatten()
            .take(500)
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                (entry.file_type().ok()?.is_file() && crate::workspace::note_path(&path))
                    .then_some(path)
            });
        let tree = self.tree_paths.borrow();
        let mut paths: Vec<_> = nearby
            .chain(tree.iter().cloned())
            .chain(session.recent.iter().cloned())
            .collect();
        paths.sort_unstable();
        paths.dedup();
        paths
            .into_iter()
            .filter_map(|path| {
                let relative = workspace
                    .and_then(|root| path.strip_prefix(root).ok())
                    .unwrap_or_else(|| Path::new(path.file_name().unwrap_or_default()));
                let title = relative.with_extension("").to_str()?.replace('\\', "/");
                if title.contains(['[', ']', '|', '#']) {
                    return None;
                }
                Some((title, path))
            })
            .collect()
    }

    unsafe fn wikilink_command(&self, command: usize, text: &str, caret: usize) -> bool {
        let Some(link) = editor::wiki_at(text, caret) else {
            return false;
        };
        let parent = GetParent(self.source.get());
        let candidates = self.wiki_candidates();
        if command == 13 {
            let want = editing::note_key(link.target);
            let found = candidates
                .iter()
                .find(|(title, _)| title.eq_ignore_ascii_case(link.target))
                .or_else(|| {
                    (!link.target.contains('/'))
                        .then(|| {
                            candidates
                                .iter()
                                .find(|(title, _)| editing::note_key(title) == want)
                        })
                        .flatten()
                });
            if let Some((_, path)) = found {
                if GetKeyState(16) < 0 {
                    // Shift previews the word content in the selected note.
                    match OpenNote::open(path) {
                        Ok(note) => {
                            let summary = note
                                .markdown()
                                .lines()
                                .filter(|line| !line.trim().is_empty())
                                .take(7)
                                .collect::<Vec<_>>()
                                .join("\r\n");
                            let summary: String = summary.chars().take(720).collect();
                            message(
                                parent,
                                &format!(
                                    "{}\r\n\r\n{summary}",
                                    path.file_name().unwrap_or_default().to_string_lossy()
                                ),
                                MB_OK,
                            );
                        }
                        Err(error) => {
                            message(parent, &format!("{error:#}"), MB_OK | MB_ICONERROR);
                        }
                    }
                } else {
                    self.open(parent, path.clone());
                }
            }
            return true;
        }

        let title = link.target.trim();
        let root = self
            .document
            .borrow()
            .path()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| self.session.borrow().workspace.clone());
        let create = if editor::valid_note_title(title) && root.is_some() {
            Some(format!("Create note “{title}”"))
        } else {
            None
        };
        let mut labels: Vec<_> = candidates.iter().map(|(title, _)| title.as_str()).collect();
        if let Some(label) = create.as_deref() {
            labels.push(label);
        }
        let Some(selected) = picker::choose(parent, "Link to a note", title, &labels) else {
            return true;
        };
        let selected_title = if let Some((title, _)) = candidates.get(selected) {
            title
        } else {
            let Some(root) = root else {
                return true;
            };
            let path = root.join(format!("{title}.md"));
            match storage::create(&path, String::new(), None) {
                Ok(_) => self.refresh_workspace(parent),
                Err(error) => {
                    message(
                        parent,
                        &format!("Could not create the note. {error:#}"),
                        MB_OK | MB_ICONERROR,
                    );
                    return true;
                }
            }
            title
        };
        let (replacement, end) = if link.closed {
            (selected_title.to_owned(), link.range.end)
        } else {
            (
                format!("{selected_title}{}]]", link.suffix),
                link.range.end + link.suffix.chars().count(),
            )
        };
        let caret = link.range.start + replacement.chars().count();
        self.apply_edit(
            text,
            Edit {
                start: link.range.start,
                end,
                text: replacement,
                select: (caret, caret),
            },
        );
        true
    }

    unsafe fn edit_key(&self, event: &MSG) -> bool {
        if event.hwnd != self.source.get() || self.mode.get() == Mode::Source {
            return false;
        }
        let action = match (event.message, event.wParam) {
            (WM_KEYDOWN, 13 | 32 | 66 | 73 | 75 | 86) if GetKeyState(VK_CONTROL as i32) < 0 => {
                event.wParam
            }
            (WM_CHAR, 13 | 47) => event.wParam,
            (WM_CHAR, key)
                if char::from_u32(key as u32)
                    .is_some_and(|ch| editing::pair(ch).is_some() || ")]}".contains(ch)) =>
            {
                key
            }
            _ => return false,
        };
        if event.message == WM_KEYDOWN && action == 86 {
            return self.paste();
        }
        let text = self.source_text();
        let (start, end) = self.selection(&text);
        if event.message == WM_KEYDOWN && matches!(action, 13 | 32) {
            return start == end && self.wikilink_command(action, &text, start);
        }
        if event.message == WM_CHAR && action == 47 {
            let before: String = text.chars().take(start).collect();
            if start != end
                || !before
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .is_empty()
                || editing::in_code(&before)
            {
                return false;
            }
            let labels: Vec<_> = INSERTIONS.iter().map(|entry| entry.0).collect();
            let Some(index) = picker::choose(
                GetParent(self.source.get()),
                "Insert into note",
                "",
                &labels,
            ) else {
                return true;
            };
            let (_, insert, selection) = INSERTIONS[index];
            let (from, to) = selection.unwrap_or_else(|| {
                let end = insert.chars().count();
                (end, end)
            });
            self.apply_edit(
                &text,
                Edit {
                    start,
                    end,
                    text: insert.to_owned(),
                    select: (start + from, start + to),
                },
            );
            return true;
        }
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

    unsafe fn style_editor(&self, mode: Mode) {
        let source = self.source.get();
        let anchor = visible_character(source);
        let format = CharFormat::source(self.colors().text, mode);
        let populating = self.populating.replace(true);
        SendMessageW(
            source,
            EM_SETCHARFORMAT,
            SCF_ALL,
            (&format as *const CharFormat) as isize,
        );
        self.populating.set(populating);
        restore_character(source, anchor);
    }

    unsafe fn show_mode(&self, parent: HWND, mode: Mode) {
        if mode != Mode::Read {
            self.load_editor();
        }
        let previous = self.mode.replace(mode);
        if (previous == Mode::Live) != (mode == Mode::Live) {
            self.style_editor(mode);
        }
        if matches!(mode, Mode::Read | Mode::Split) {
            self.render();
        } else if let Some(worker) = self.worker.borrow().as_ref() {
            worker.cancel();
        }
        self.layout(parent);
        for &button in self.buttons.borrow().iter() {
            InvalidateRect(button, null(), 1);
        }
        SetFocus(if mode == Mode::Read {
            self.reader.get()
        } else {
            self.source.get()
        });
    }

    fn media_origin(&self) -> Option<media::Source> {
        self.document
            .borrow()
            .file
            .as_ref()
            .map(|file| media::Source {
                path: file.path.clone(),
                note: file.note.clone(),
            })
    }

    fn media_palette(&self) -> smd_document::mermaid::Palette {
        let colors = self.colors();
        let css = |value| seed::hex(from_rgb(value));
        smd_document::mermaid::Palette {
            background: css(colors.canvas),
            foreground: css(colors.text),
            surface: css(colors.surface),
            alternate: css(colors.surface),
            accent: css(colors.accent),
        }
    }

    unsafe fn render(&self) {
        let markdown = if self.document.borrow().dirty {
            self.source_text()
        } else {
            self.document.borrow().text().to_owned()
        };
        let colors = self.colors();
        if let Some(worker) = self.worker.borrow().as_ref() {
            worker.request(reader::Preview {
                source: markdown,
                text: colors.text,
                accent: colors.accent,
                origin: self.media_origin(),
                palette: self.media_palette(),
                initial: !self.reader_ready.get(),
            });
        }
    }

    unsafe fn present(&self) {
        if let Some(formatted) = self.worker.borrow().as_ref().and_then(Reader::take) {
            let reader = self.reader.get();
            let first = !self.reader_ready.replace(true);
            paint_rtf(reader, &formatted);
            if first {
                ShowWindow(reader, SW_SHOWNA);
                restore_character(reader, self.document.borrow().reader_anchor);
                if self.mode.get() == Mode::Read {
                    let parent = GetParent(reader);
                    if GetFocus() == parent || GetFocus().is_null() && GetForegroundWindow() == parent {
                        SetFocus(reader);
                    }
                }
            }
        }
    }

    unsafe fn toggle_fullscreen(&self, hwnd: HWND) {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if let Some(placement) = self.fullscreen.take() {
            SetWindowLongW(hwnd, GWL_STYLE, (style | WS_OVERLAPPEDWINDOW) as i32);
            SetWindowPlacement(hwnd, &placement);
            SetWindowPos(
                hwnd, null_mut(), 0, 0, 0, 0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        } else {
            let mut placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let mut monitor = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut placement) == 0
                || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
            {
                return;
            }
            self.fullscreen.set(Some(placement));
            SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW) as i32);
            let rect = monitor.rcMonitor;
            SetWindowPos(
                hwnd, null_mut(), rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.apply_theme(hwnd);
        self.show_mode(hwnd, self.mode.get());
    }

    unsafe fn change_zoom(&self, command: usize) {
        let current = self.zoom.get() as f64;
        let next = match command {
            ZOOM_IN => (current * 1.1).round() as usize,
            ZOOM_OUT => (current / 1.1).round() as usize,
            _ => 100,
        };
        let next = next.clamp(40, 300);
        if self.zoom.replace(next) != next {
            self.session.borrow_mut().zoom = Some(next);
            self.apply_zoom();
            let button = GetDlgItem(GetParent(self.reader.get()), ZOOM_RESET as i32);
            InvalidateRect(button, null(), 0);
        }
    }

    unsafe fn apply_zoom(&self) {
        for edit in [self.source.get(), self.reader.get()] {
            let anchor = visible_character(edit);
            SendMessageW(edit, EM_SETZOOM, self.zoom.get(), 100);
            restore_character(edit, anchor);
        }
    }

    unsafe fn present_steps(&self, parent: HWND) {
        let decks = crate::projection::decks(&self.source_text());
        if decks.is_empty() {
            message(parent, "This note has no step cards.", MB_OK);
            return;
        }
        let choices: Vec<_> = decks
            .iter()
            .map(|deck| {
                if deck.title.is_empty() {
                    deck.steps[0].label.as_str()
                } else {
                    deck.title.as_str()
                }
            })
            .collect();
        let selected = if decks.len() == 1 {
            Some(0)
        } else {
            picker::choose(parent, "Choose step cards", "", &choices)
        };
        if let Some(deck) = selected.and_then(|index| decks.into_iter().nth(index)) {
            let colors = self.colors();
            presenter::open(
                parent,
                deck,
                self.media_origin(),
                self.media_palette(),
                [colors.canvas, colors.text, colors.accent],
            );
        }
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
                if use_new_path {
                    self.refresh_workspace(parent);
                }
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

unsafe fn add_tree_item(
    tree: HWND,
    parent: HTREEITEM,
    entry: &Entry,
    depth: usize,
    paths: &mut Vec<PathBuf>,
    budget: &mut usize,
) -> HTREEITEM {
    if *budget == 0 {
        return TVI_ROOT;
    }
    *budget -= 1;
    let name = entry.path.file_name().unwrap_or(entry.path.as_os_str());
    let mut name = wide(&name.to_string_lossy());
    let parameter = if depth > 0 && entry.children.is_empty() {
        paths.push(entry.path.clone());
        paths.len() as isize
    } else {
        0
    };
    let item = TVITEMW {
        mask: TVIF_TEXT | TVIF_PARAM,
        pszText: name.as_mut_ptr(),
        lParam: parameter,
        ..Default::default()
    };
    let insert = TVINSERTSTRUCTW {
        hParent: parent,
        hInsertAfter: TVI_LAST,
        Anonymous: TVINSERTSTRUCTW_0 { item },
    };
    let handle = SendMessageW(
        tree,
        TVM_INSERTITEMW,
        0,
        (&insert as *const TVINSERTSTRUCTW) as isize,
    ) as HTREEITEM;
    if handle != 0 {
        for child in &entry.children {
            if *budget == 0 {
                break;
            }
            add_tree_item(tree, handle, child, depth + 1, paths, budget);
        }
    }
    handle
}

unsafe fn choose_workspace(parent: HWND) -> Option<PathBuf> {
    let mut label = [0u16; 260];
    let mut path = vec![0u16; 32_768];
    let title = wide("Choose a folder for your notes");
    let browse = BROWSEINFOW {
        hwndOwner: parent,
        pszDisplayName: label.as_mut_ptr(),
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        ..Default::default()
    };
    let item = SHBrowseForFolderW(&browse);
    if item.is_null() {
        return None;
    }
    let accepted = SHGetPathFromIDListEx(item, path.as_mut_ptr(), path.len() as u32, 0);
    CoTaskMemFree(item.cast());
    if accepted == 0 {
        return None;
    }
    let end = path.iter().position(|unit| *unit == 0)?;
    PathBuf::from(OsString::from_wide(&path[..end]))
        .canonicalize()
        .ok()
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
struct TextLength {
    flags: u32,
    code_page: u32,
}

#[repr(C)]
struct GetText {
    capacity_bytes: u32,
    flags: u32,
    code_page: u32,
    default_char: *const u8,
    used_default_char: *mut i32,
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
    fn source(color: u32, mode: Mode) -> Self {
        let family = if mode == Mode::Live { "Manrope" } else { "JetBrains Mono" };
        let mut face = [0; 32];
        for (slot, unit) in face.iter_mut().zip(family.encode_utf16()) {
            *slot = unit;
        }
        Self {
            size: std::mem::size_of::<Self>() as u32,
            mask: CFM_COLOR | CFM_FACE | CFM_SIZE,
            effects: 0,
            height: if mode == Mode::Live { 270 } else { 216 },
            offset: 0,
            color,
            charset: 1,
            pitch: 0,
            face,
        }
    }
}

unsafe fn visible_character(edit: HWND) -> isize {
    let line = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
    SendMessageW(edit, EM_LINEINDEX, line as usize, 0).max(0)
}

unsafe fn restore_character(edit: HWND, character: isize) {
    let line = SendMessageW(edit, EM_EXLINEFROMCHAR, 0, character);
    let current = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
    if line >= 0 && line != current {
        SendMessageW(edit, EM_LINESCROLL, 0, line - current);
    }
}

pub(crate) unsafe fn paint_rtf(reader: HWND, formatted: &str) {
    let anchor = visible_character(reader);
    let mut start = 0u32;
    let mut end = 0u32;
    SendMessageW(reader, EM_GETSEL, (&mut start as *mut u32) as usize, (&mut end as *mut u32) as isize);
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
    if start != end {
        SendMessageW(reader, EM_SETSEL, start as usize, end as isize);
    }
    restore_character(reader, anchor);
    SendMessageW(reader, EM_SETREADONLY, 1, 0);
    SendMessageW(reader, WM_SETREDRAW, 1, 0);
    InvalidateRect(reader, null(), 1);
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
    file_dialog(
        parent,
        save,
        "Super MD notes\0*.md;*.fmd;*.smd;*.markdown\0All files\0*.*\0\0",
        "md",
    )
}

unsafe fn file_dialog(parent: HWND, save: bool, filter: &str, suffix: &str) -> Option<PathBuf> {
    let mut file = vec![0_u16; 32_768];
    let filters = wide(filter);
    let suffix = wide(suffix);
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

unsafe extern "system" fn tabs_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(tabs_proc), id);
    } else if msg == WM_ERASEBKGND {
        let window = &*(state as *const Window);
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect);
        let brush = CreateSolidBrush(window.colors().tabs);
        FillRect(wparam as HDC, &rect, brush);
        DeleteObject(brush);
        return 1;
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(edit_proc), id);
    } else if msg == WM_DROPFILES {
        let window = &*(state as *const Window);
        window.drop_image(wparam as HDROP);
        return 0;
    } else if msg == WM_PASTE {
        let window = &*(state as *const Window);
        if window.mode.get() != Mode::Source && window.paste() {
            return 0;
        }
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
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
        WM_SYSCOLORCHANGE | WM_SETTINGCHANGE => {
            window.apply_theme(hwnd);
            if matches!(window.mode.get(), Mode::Read | Mode::Split) {
                window.render();
            }
        }
        reader::READY => window.present(),
        TREE_READY => window.show_workspace(),
        EXPORT_DONE => window.finish_export(hwnd),
        WM_GETMINMAXINFO if lparam != 0 => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            info.ptMinTrackSize.x = window.scale(hwnd, 905);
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
            let colors = window.colors();
            let brush = CreateSolidBrush(colors.canvas);
            FillRect(wparam as HDC, &rect, brush);
            DeleteObject(brush);
            if window.fullscreen.get().is_none() {
                let band = RECT {
                    top: window.scale(hwnd, 46),
                    bottom: window.scale(hwnd, 92),
                    ..rect
                };
                let brush = CreateSolidBrush(colors.tabs);
                FillRect(wparam as HDC, &band, brush);
                DeleteObject(brush);
            }
            return 1;
        }
        WM_NOTIFY if lparam != 0 => {
            let header = &*(lparam as *const NMHDR);
            if header.idFrom == TREE && header.code == NM_DBLCLK {
                window.open_tree_note(hwnd);
            }
            if header.idFrom == TAB_STRIP && header.code == TCN_SELCHANGE {
                let tab = SendMessageW(window.tabs.get(), TCM_GETCURSEL, 0, 0);
                if tab >= 0 {
                    window.select(hwnd, tab as usize);
                }
            }
        }
        WM_DRAWITEM if lparam != 0 => {
            let item = &*(lparam as *const DRAWITEMSTRUCT);
            if item.CtlID as usize == TAB_STRIP {
                window.draw_tab(item);
            } else {
                window.draw_button(item);
            }
            return 1;
        }
        WM_COMMAND => match (wparam & 0xffff, wparam >> 16) {
            (OPEN, 0) => {
                if let Some(path) = choose_file(hwnd, false) {
                    window.open(hwnd, path);
                }
            }
            (RECENT | SETTINGS | EXPORT_MENU, 0) => {
                let command = window.popup(hwnd, wparam & 0xffff);
                if command != 0 {
                    SendMessageW(hwnd, WM_COMMAND, command, 0);
                }
            }
            (COMMANDS, 0) => window.quick_switcher(hwnd),
            (LIGHT | DARK | RESET_SEED, 0) => {
                let command = wparam & 0xffff;
                if command == RESET_SEED {
                    window.session.borrow_mut().seed = None;
                } else {
                    window.session.borrow_mut().dark = command == DARK;
                }
                window.apply_theme(hwnd);
                window.show_mode(hwnd, window.mode.get());
            }
            (SEED, 0) => window.choose_seed(hwnd),
            (PDF | THEMED_PDF | OBSIDIAN, 0) => window.begin_export(hwnd, wparam & 0xffff),
            (WORDS, 0) => {
                let text = window.source_text();
                let words = text
                    .split_whitespace()
                    .filter(|word| word.chars().any(char::is_alphanumeric))
                    .count();
                let characters = text.chars().filter(|ch| !matches!(ch, '\r' | '\n')).count();
                let minutes = words.div_ceil(200);
                message(
                    hwnd,
                    &format!("{words} words · {characters} characters · {minutes} min read"),
                    MB_OK,
                );
            }
            (REPAIR, 0) => window.repair_math(hwnd),
            (PRESENT_STEPS, 0) => window.present_steps(hwnd),
            (VIEW_MEDIA, 0) => {
                if let Some(deck) = crate::projection::media_deck(&window.source_text()) {
                    let colors = window.colors();
                    presenter::open(
                        hwnd,
                        deck,
                        window.media_origin(),
                        window.media_palette(),
                        [colors.canvas, colors.text, colors.accent],
                    );
                } else {
                    message(hwnd, "This note has no images or diagrams.", MB_OK);
                }
            }

            (AGENTS, 0) => window.agents(hwnd),
            (SAVE_AS, 0) => window.save(hwnd, true),
            (action @ (UNDO | REDO), 0) => {
                let message = if action == UNDO { EM_UNDO } else { EM_REDO };
                if window.source_loaded.get()
                    && SendMessageW(window.source.get(), message, 0, 0) != 0
                    && window.mode.get() == Mode::Read
                {
                    window.render();
                }
            }
            (CLEAR_RECENT, 0) => window.session.borrow_mut().recent.clear(),
            (id @ RECENT_FIRST..=211, 0) => {
                let path = window
                    .session
                    .borrow()
                    .recent
                    .get(id - RECENT_FIRST)
                    .cloned();
                if let Some(path) = path {
                    window.open(hwnd, path);
                }
            }
            (WORKSPACE, 0) => {
                if let Some(path) = choose_workspace(hwnd) {
                    window.session.borrow_mut().workspace = Some(path);
                    window.layout(hwnd);
                    window.refresh_workspace(hwnd);
                }
            }
            (id @ (ZOOM_IN | ZOOM_OUT | ZOOM_RESET), 0) => window.change_zoom(id),
            (FULLSCREEN, 0) => window.toggle_fullscreen(hwnd),
            (LIVE, 0) => window.show_mode(hwnd, Mode::Live),
            (READ, 0) => window.show_mode(hwnd, Mode::Read),
            (SOURCE, 0) => window.show_mode(hwnd, Mode::Source),
            (SPLIT, 0) => window.show_mode(hwnd, Mode::Split),
            (SAVE, 0) => window.save(hwnd, false),
            (CLOSE_TAB, 0) => window.close_tab(hwnd),
            (NEXT_TAB, 0) => {
                let count = window.inactive.borrow().len() + 1;
                window.select(hwnd, (window.active.get() + 1) % count);
            }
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
            if window.exporting.get() {
                message(hwnd, "The export is still running.", MB_OK);
                return 0;
            }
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
            window.scan_revision.fetch_add(1, Ordering::AcqRel);
            window.worker.replace(None);
            window.cloud.replace(None);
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
    let zoom = session.zoom.unwrap_or(100).clamp(40, 300);
    let _fonts = crate::fonts::Bundled::register();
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
            wide("Manrope").as_ptr(),
        )
    };
    let window = Box::new(Window {
        source: Cell::new(null_mut()),
        source_loaded: Cell::new(false),
        worker: RefCell::new(None),
        tabs: Cell::new(null_mut()),
        tree: Cell::new(null_mut()),
        tree_paths: RefCell::new(Vec::new()),
        scan_revision: Arc::new(AtomicUsize::new(0)),
        scanned_workspace: Arc::new(Mutex::new(None)),
        inactive: RefCell::new(Vec::new()),
        active: Cell::new(0),
        session: RefCell::new(session),
        session_path,
        reader: Cell::new(null_mut()),
        reader_ready: Cell::new(false),
        zoom: Cell::new(zoom),
        fullscreen: Cell::new(None),
        buttons: RefCell::new(Vec::new()),
        icons: OnceCell::new(),
        mode: Cell::new(Mode::Read),
        document: RefCell::new(Document::default()),
        populating: Cell::new(false),
        font,
        palette: Cell::new(palette(false)),
        exporting: Cell::new(false),
        cloud: RefCell::new(None),
        export_result: Arc::new(Mutex::new(None)),
        custom_colors: RefCell::new([0x00ff_ffff; 16]),
    });
    unsafe {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES | ICC_TREEVIEW_CLASSES,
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
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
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
        window.refresh_workspace(hwnd);
        let mut event = MSG::default();
        while GetMessageW(&mut event, null_mut(), 0, 0) > 0 {
            if event.message == WM_KEYDOWN
                && (event.wParam == 0x7a || event.wParam == 27 && window.fullscreen.get().is_some())
            {
                if event.lParam & (1 << 30) == 0 {
                    window.toggle_fullscreen(hwnd);
                }
                continue;
            }
            if event.hwnd == window.tree.get() && event.message == WM_KEYDOWN && event.wParam == 13
            {
                window.open_tree_note(hwnd);
                continue;
            }
            if event.message == WM_KEYDOWN && GetKeyState(VK_CONTROL as i32) < 0 {
                let command = match event.wParam {
                    9 => NEXT_TAB,
                    79 => OPEN,
                    80 => COMMANDS,
                    83 => SAVE,
                    87 => CLOSE_TAB,
                    89 => REDO,
                    90 if GetKeyState(VK_SHIFT as i32) < 0 => REDO,
                    90 => UNDO,
                    0xbb | 0x6b => ZOOM_IN,
                    0xbd | 0x6d => ZOOM_OUT,
                    0x30 | 0x60 => ZOOM_RESET,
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
