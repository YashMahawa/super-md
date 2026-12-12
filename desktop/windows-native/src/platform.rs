use crate::{
    accents, agent, chrome, clipboard, editor,
    export::{self, Format},
    find,
    icons::{Icon, Icons},
    live, media, menu, picker, presenter, prompt, read_surface, reader, seed,
    session::{Mode, Session, Theme},
    settings, sidebar,
    storage::{self, OpenNote},
    tips,
    workspace::Entry,
};
use smd_document::editing::{self, Edit};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::{Dwm::*, Gdi::*};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize, CF_UNICODETEXT};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_CHARFROMPOS, EM_EMPTYUNDOBUFFER, EM_GETFIRSTVISIBLELINE, EM_GETSEL,
    EM_LIMITTEXT, EM_LINEINDEX, EM_LINESCROLL, EM_REPLACESEL, EM_SCROLLCARET, EM_SETRECTNP,
    EM_SETSEL, EM_UNDO, NMHDR, ODS_FOCUS, WM_MOUSEHOVER, WM_MOUSELEAVE,
};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryPoint,
    RemoveWindowSubclass, SHBrowseForFolderW, SHGetPathFromIDListEx, SetWindowSubclass,
    BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[path = "platform_access.rs"]
mod a11y;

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
const TAB_CLASS: *const u16 = windows_sys::w!("SuperMD.Tabs");
const LIGHT: usize = 112;
const DARK: usize = 113;
const CLEAR_RECENT: usize = 114;
const WORKSPACE: usize = 115;
const TREE: usize = 116;
const SEED: usize = 117;
const RESET_SEED: usize = 118;
const TREE_READY: u32 = WM_APP + 2;
pub const WORKSPACE_OPEN: u32 = WM_APP + 9;
const PDF: usize = 119;
const THEMED_PDF: usize = 120;
const OBSIDIAN: usize = 121;
const PORTABLE: usize = 175;
const NEW_WINDOW: usize = 176;
const SEARCH_FOLDER: usize = 177;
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
const NEW_TAB: usize = 137;
const SIDEBAR: usize = 138;
const FIND: usize = 139;
const SHARE: usize = 140;
const MORE: usize = 141;
const ZOOM_SLIDER: usize = 142;
const CENTER_LOCK: usize = 143;
const FIND_ENTRY: usize = 144;
const FIND_STATUS: usize = 145;
const FIND_PREVIOUS: usize = 146;
const FIND_NEXT: usize = 147;
const FIND_CLOSE: usize = 148;
const FIND_CASE: usize = 151;
const FIND_WORD: usize = 152;
const FIND_REGEX: usize = 153;
const REPLACE_ENTRY: usize = 154;
const REPLACE_ONE: usize = 155;
const REPLACE_ALL: usize = 156;
const REPLACE_OPEN: usize = 157;
const REPLACE_TOGGLE: usize = 158;
const REPLACE_ACTIONS: &[(usize, &str)] = &[(REPLACE_ONE, "Replace"), (REPLACE_ALL, "Replace all")];
pub const FIND_DOCUMENT_READY: u32 = WM_APP + 4;
pub const READER_MENU: u32 = WM_APP + 5;
pub const READER_MEDIA: u32 = WM_APP + 6;
pub const READER_STEP: u32 = WM_APP + 7;
/// A Python cell's Run pill (wparam: block index).
pub const READER_RUN: u32 = WM_APP + 23;
const CELL_DONE: u32 = WM_APP + 24;
const READER_COPY: usize = 149;
const READER_SELECT_ALL: usize = 150;
const READER_COPY_IMAGE: usize = 160;
const READER_COPY_SVG: usize = 161;
const READER_COPY_TEX: usize = 162;
const READER_COPY_TABLE: usize = 163;
const READER_COPY_CODE: usize = 164;
const MINIMIZE: usize = 170;
const MAXIMIZE: usize = 171;
const CLOSE_WINDOW: usize = 172;
const STUDY_TIMER: usize = 4;
const STUDY_SLIDE_TIMER: usize = 5;
/// The mode pill springing into place after a switch.
const MODE_TIMER: usize = 6;
const MODE_SECONDS: f32 = 0.32;
/// The workspace sidebar sliding in.
const SIDEBAR_TIMER: usize = 7;
const SIDEBAR_SECONDS: f32 = 0.26;
const STUDY_CLASS: *const u16 = windows_sys::w!("SuperMD.Study");
/// The study bar's buttons, right to left.
const STUDY_BUTTONS: &[(usize, &str)] = &[
    (CENTER_LOCK, "Lock document to centre"),
    (FULLSCREEN, "Exit fullscreen (Esc · F11)"),
    (EXPORT_MENU, "Export"),
    (SAVE, "Save note"),
];
const FIND_ACTIONS: &[(usize, &str)] = &[
    (FIND_STATUS, "Match count"),
    (FIND_PREVIOUS, "Previous match"),
    (FIND_NEXT, "Next match"),
    (FIND_CASE, "Match case"),
    (FIND_WORD, "Match whole word"),
    (FIND_REGEX, "Regular expression"),
    (REPLACE_TOGGLE, "Find and replace"),
    (FIND_CLOSE, "Close find"),
];

const TOOLBAR: &[(usize, &str)] = &[
    (SIDEBAR, "Workspace folders"),
    (WORKSPACE, "Open folder"),
    (OPEN, "Open note"),
    (SAVE, "Save note"),
    (UNDO, "Undo"),
    (REDO, "Redo"),
    (FIND, "Find in note"),
    (AGENTS, "AI agents"),
    (SHARE, "Share note"),
    (MORE, "More note actions"),
    (EXPORT_MENU, "Export"),
    (SETTINGS, "Settings"),
    (MINIMIZE, "Minimize"),
    (MAXIMIZE, "Maximize"),
    (CLOSE_WINDOW, "Close"),
    (LIVE, "Live"),
    (SOURCE, "Source"),
    (READ, "Read"),
    (SPLIT, "Split"),
    (ZOOM_SLIDER, "Content zoom"),
    (ZOOM_RESET, "Reset zoom"),
    (FULLSCREEN, "Study fullscreen"),
    (CENTER_LOCK, "Lock document to centre"),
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
    (PORTABLE, "Export Reze…"),
    (NEW_WINDOW, "New window"),
    (SEARCH_FOLDER, "Search across notes"),
];
const INSERTIONS: &[(&str, &str, Option<(usize, usize)>)] = &[
    ("Heading", "## Heading", Some((3, 10))),
    ("Task list", "- [ ] Task", Some((6, 10))),
    ("Callout", "> [!note] Note\n> Details", Some((17, 24))),
    ("Display equation", "$$\nx^2\n$$", Some((3, 6))),
    ("Code block", "```\ncode\n```", Some((4, 8))),
    ("Mermaid diagram", "```mermaid\nflowchart LR\n  A --> B\n```", None),
    ("Table", "| A | B |\n|---|---|\n|   |   |", None),
    ("Step cards", "```reze-steps\n# Steps\n## First step\nDescribe the first step.\n## Second step\nDescribe the second step.\n```", None),
    ("Horizontal rule", "---", None),
];
const EXPORT_DONE: u32 = WM_APP + 3;
const AGENT_REQUEST: u32 = WM_APP + 21;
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
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const EM_SETCHARFORMAT: u32 = WM_USER + 68;
const EM_SETTEXTMODE: u32 = WM_USER + 89;
const EM_REDO: u32 = WM_USER + 84;
const EM_PASTESPECIAL: u32 = WM_USER + 64;
const TM_RICHTEXT: usize = 2;
const LIVE_TIMER: usize = 2;
const LIVE_SCROLL_TIMER: usize = 3;
const TM_MULTILEVELUNDO: usize = 8;
const SCF_ALL: usize = 4;
const EM_EXLINEFROMCHAR: u32 = WM_USER + 54;
const EM_SETZOOM: u32 = WM_USER + 225;
const CFM_FACE: u32 = 0x2000_0000;
const CFM_SIZE: u32 = 0x8000_0000;
const CFM_COLOR: u32 = 0x4000_0000;
const ENM_CHANGE: isize = 1;
#[derive(Clone, Copy)]
struct Palette {
    canvas: u32,
    tabs: u32,
    surface: u32,
    surface_low: u32,
    text: u32,
    accent: u32,
    on_accent: u32,
    outline: u32,
    /// On-surface-variant: muted text and task box borders.
    muted: u32,
    /// Material secondary-container and its ink: chosen rows, the active
    /// tab, tonal buttons, as GTK and Android paint them.
    secondary: u32,
    on_secondary: u32,
    tertiary: u32,
    backdrop: accents::Backdrop,
}

/// GDI colours from Material roles (0xRRGGBB) for one swatch.
fn palette_from(roles: accents::Roles) -> Palette {
    let s = roles.scheme;
    Palette {
        canvas: from_rgb(s.surface),
        tabs: from_rgb(s.surface),
        surface: from_rgb(s.surface_high),
        surface_low: from_rgb(s.surface_low),
        text: from_rgb(s.on_surface),
        accent: from_rgb(s.primary),
        on_accent: from_rgb(s.on_primary),
        outline: from_rgb(s.outline_variant),
        muted: from_rgb(s.on_surface_variant),
        secondary: from_rgb(s.secondary_container),
        on_secondary: from_rgb(s.on_secondary_container),
        tertiary: from_rgb(s.tertiary),
        backdrop: roles.backdrop,
    }
}

/// The Windows accent colour (0xRRGGBB), when the desktop sets one.
unsafe fn system_accent() -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let status = RegGetValueW(
        HKEY_CURRENT_USER,
        windows_sys::w!("Software\\Microsoft\\Windows\\DWM"),
        windows_sys::w!("AccentColor"),
        RRF_RT_REG_DWORD,
        null_mut(),
        (&mut value as *mut u32).cast(),
        &mut size,
    );
    // Stored as 0xAABBGGRR.
    (status == 0).then(|| (value & 0xff) << 16 | (value & 0xff00) | (value >> 16) & 0xff)
}

fn from_rgb(value: u32) -> u32 {
    rgb(value >> 16, (value >> 8) & 255, value & 255)
}

/// The find card's fields and buttons: lighter than the card, as Linux.
fn find_field(colors: &Palette) -> u32 {
    mix(colors.surface, colors.canvas, 60)
}

fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let channel = |shift: u32| -> u32 {
        (((a >> shift) & 255_u32) * (100 - percent) + ((b >> shift) & 255_u32) * percent + 50_u32)
            / 100_u32
    };
    rgb(channel(0), channel(8), channel(16))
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
    reader_anchor: read_surface::Anchor,
    source_anchor: isize,
    step_positions: crate::projection::StepPositions,
    /// This tab's own undo history, kept across tab switches (the shared
    /// editor's undo stack is cleared when another note loads into it):
    /// the text as it stood at each pause in typing.
    history: Vec<String>,
    future: Vec<String>,
    /// The text at the last pause; `history` entries from `native_from` on
    /// were made since the note last loaded, so the editor can undo them.
    settled: Option<String>,
    native_from: usize,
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
    /// The editor's overlay scrollbar (Live and Source), as Read's: when it
    /// last moved, whether the pointer is over it, the grab while dragged.
    bar_seen: Cell<Option<std::time::Instant>>,
    bar_hover: Cell<bool>,
    bar_drag: Cell<Option<i32>>,
    bar_line: Cell<isize>,
    /// Split: the reader leads scrolling (it had the last input), and a
    /// pane is being moved to follow the other.
    split_reader_leads: Cell<bool>,
    split_busy: Cell<bool>,
    /// Split: the source's last synced scroll position.
    split_source_y: Cell<i32>,
    source_loaded: Cell<bool>,
    /// The note changed on disk while it had unsaved edits, and that was said.
    disk_notice: Cell<bool>,
    editor_fonts: OnceCell<crate::fonts::Bundled>,
    live: RefCell<Option<live::Projection>>,
    /// Set while Read is shown after Live: Live's styling stays in the hidden
    /// editor and is reused on the way back if this key (text and look) still matches.
    live_parked: Cell<Option<u64>>,
    live_needs_parse: Cell<bool>,
    /// Live's rendered blocks: Read surfaces inside the editor.
    live_embeds: RefCell<crate::live_embeds::Embeds>,
    /// Pictures for Live's inline formulas and images.
    live_art: RefCell<crate::live_art::LiveArt>,
    /// Set while the rendered blocks are being laid over the editor.
    placing: Cell<bool>,
    tabs: Cell<HWND>,
    tab_names: RefCell<Vec<Vec<u16>>>,
    chrome: OnceCell<Option<chrome::Canvas>>,
    tree: Cell<HWND>,
    scan_revision: Arc<AtomicUsize>,
    scanned_workspace: Arc<Mutex<Option<Entry>>>,
    inactive: RefCell<Vec<Document>>,
    active: Cell<usize>,
    session: RefCell<Session>,
    session_path: Option<PathBuf>,
    reader: Cell<HWND>,
    zoom: Cell<usize>,
    zoom_drag: Cell<bool>,
    sidebar_open: Cell<bool>,
    find_active: Cell<bool>,
    find_index: Cell<usize>,
    find_options: Cell<find::Options>,
    find_status: RefCell<String>,
    find_background: Cell<HBRUSH>,
    /// The Replace row is open (the bar's Replace toggle, Ctrl+H).
    replace_shown: Cell<bool>,
    /// The find card, its band and its two fields, for painting.
    find_rects: Cell<[RECT; 4]>,
    fullscreen: Cell<Option<WINDOWPLACEMENT>>,
    /// The toolbar button under the pointer.
    hovered: Cell<usize>,
    /// Fullscreen's study bar: shown, sliding, waiting to hide.
    study: Cell<HWND>,
    study_shown: Cell<bool>,
    study_slide: Cell<Option<(std::time::Instant, bool)>>,
    mode_pop: Cell<Option<std::time::Instant>>,
    sidebar_slide: Cell<Option<std::time::Instant>>,
    study_hover: Cell<usize>,
    tooltip: Cell<HWND>,
    buttons: RefCell<Vec<HWND>>,
    icons: RefCell<Icons>,
    mode: Cell<Mode>,
    document: RefCell<Document>,
    palette: Cell<Palette>,
    exporting: Cell<bool>,
    cloud: RefCell<Option<agent::Cloud>>,
    bridge: RefCell<Option<crate::bridge::Bridge>>,
    /// Python cell output for the open note, and the runs in progress.
    cells: RefCell<HashMap<u64, crate::python::CellView>>,
    cell_runs: RefCell<HashMap<u64, Arc<AtomicBool>>>,
    cells_note: RefCell<Option<PathBuf>>,
    export_result: Arc<Mutex<Option<anyhow::Result<()>>>>,
    populating: Cell<bool>,
    font: Cell<HFONT>,
}

impl Window {
    unsafe fn add_controls(&self, parent: HWND, instance: HINSTANCE) -> bool {
        self.font.set(chrome_font(parent));
        self.tooltip.set(tips::create(parent, instance));
        for &(id, name) in TOOLBAR {
            let button = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(crate::i18n::tr(name)).as_ptr(),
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
            SetWindowSubclass(button, Some(hover_proc), 3, (self as *const Self) as usize);
            if !matches!(id, LIVE | SOURCE | READ | SPLIT | ZOOM_RESET) {
                SetWindowSubclass(
                    button,
                    Some(tooltip_proc),
                    2,
                    (self as *const Self) as usize,
                );
            }
            if id == ZOOM_SLIDER {
                SetWindowSubclass(button, Some(zoom_proc), 1, (self as *const Self) as usize);
            }
        }
        let field = CreateWindowExW(
            0,
            windows_sys::w!("EDIT"),
            null(),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            0,
            0,
            parent,
            FIND_ENTRY as HMENU,
            instance,
            null(),
        );
        if field.is_null() {
            return false;
        }
        SendMessageW(field, WM_SETFONT, self.font.get() as usize, 1);
        SendMessageW(
            field,
            0x1501,
            0,
            windows_sys::w!("Find in this note") as isize,
        );
        SendMessageW(field, EM_LIMITTEXT, 256, 0);
        let replace = CreateWindowExW(
            0,
            windows_sys::w!("EDIT"),
            null(),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            0,
            0,
            parent,
            REPLACE_ENTRY as HMENU,
            instance,
            null(),
        );
        if replace.is_null() {
            return false;
        }
        SendMessageW(replace, WM_SETFONT, self.font.get() as usize, 1);
        SendMessageW(replace, 0x1501, 0, wide(&crate::i18n::tr("Replace with")).as_ptr() as isize);
        SendMessageW(replace, EM_LIMITTEXT, 256, 0);
        for &(id, name) in FIND_ACTIONS.iter().chain(REPLACE_ACTIONS) {
            let control = CreateWindowExW(
                0,
                windows_sys::w!("BUTTON"),
                wide(name).as_ptr(),
                WS_CHILD | BS_OWNERDRAW as u32 | if id == FIND_STATUS { 0 } else { WS_TABSTOP },
                0,
                0,
                0,
                0,
                parent,
                id as HMENU,
                instance,
                null(),
            );
            if control.is_null() {
                return false;
            }
        }
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(study_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: STUDY_CLASS,
            ..Default::default()
        });
        let study = CreateWindowExW(
            0,
            STUDY_CLASS,
            windows_sys::w!("Study controls"),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            parent,
            null_mut(),
            instance,
            (self as *const Self).cast(),
        );
        self.study.set(study);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(tabs_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: TAB_CLASS,
            ..Default::default()
        });
        let tabs = CreateWindowExW(
            0,
            TAB_CLASS,
            windows_sys::w!("Note tabs"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            parent,
            TAB_STRIP as HMENU,
            instance,
            (self as *const Self).cast(),
        );
        if tabs.is_null() {
            return false;
        }
        let tree = sidebar::create(
            parent,
            instance,
            TREE,
            self.sidebar_colors(),
            self.font.get(),
        );
        if tree.is_null() {
            return false;
        }
        self.tree.set(tree);
        self.tabs.set(tabs);
        let reader = read_surface::create(parent, RENDERED as i32, self.reader_colors());
        if reader.is_null() {
            return false;
        }
        self.reader.set(reader);
        {
            let session = self.session.borrow();
            crate::formulas::BREAK_EQUATIONS.store(
                session.preferences.break_equations,
                std::sync::atomic::Ordering::Relaxed,
            );
            crate::media::IMAGE_MODE.store(session.preferences.image_appearance, std::sync::atomic::Ordering::Relaxed);
            crate::media::SVG_MODE.store(session.preferences.svg_appearance, std::sync::atomic::Ordering::Relaxed);
            crate::media::WEB_PREVIEWS.store(session.preferences.web_previews, std::sync::atomic::Ordering::Relaxed);
            crate::chrome::STRONG_FOCUS.store(session.preferences.strong_focus, std::sync::atomic::Ordering::Relaxed);
            crate::live::GRAMMAR.store(session.preferences.grammar_check, std::sync::atomic::Ordering::Relaxed);
            read_surface::REFIT.store(session.preferences.refit_zoom_out, std::sync::atomic::Ordering::Relaxed);
            read_surface::TOUCHPAD_SPEED.store(session.preferences.touchpad_speed, std::sync::atomic::Ordering::Relaxed);
            read_surface::reading(reader, session.reading, session.preferences.reduce_motion);
        }
        self.apply_zoom();
        self.apply_theme(parent);
        a11y::install(self, parent);
        true
    }

    unsafe fn create_editor(&self, parent: HWND) -> bool {
        let library = windows_sys::w!("Msftedit.dll");
        if GetModuleHandleW(library).is_null()
            && LoadLibraryExW(library, null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32).is_null()
        {
            return false;
        }
        self.editor_fonts.get_or_init(crate::fonts::Bundled::editor);
        let instance = GetWindowLongPtrW(parent, GWLP_HINSTANCE) as HINSTANCE;
        let mut bounds = RECT::default();
        GetClientRect(self.reader.get(), &mut bounds);
        let source = CreateWindowExW(
            0,
            wide("RICHEDIT50W").as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | WS_CLIPCHILDREN | (ES_MULTILINE | ES_AUTOVSCROLL) as u32,
            0,
            0,
            bounds.right.max(1),
            bounds.bottom.max(1),
            parent,
            EDIT as HMENU,
            instance,
            null(),
        );
        if source.is_null() {
            return false;
        }
        // Rich Edit keeps source offsets intact while Live styles syntax ranges.
        if SendMessageW(source, EM_SETTEXTMODE, TM_RICHTEXT | TM_MULTILEVELUNDO, 0) != 0 {
            DestroyWindow(source);
            return false;
        }
        self.source.set(source);
        a11y::label_editor(source);
        // Advanced typography: kerning, ligatures and sub-pixel positions,
        // as modern Windows apps (Notepad, WordPad) draw Rich Edit text.
        const EM_SETTYPOGRAPHYOPTIONS: u32 = WM_USER + 202;
        const TO_ADVANCEDTYPOGRAPHY: usize = 1;
        SendMessageW(source, EM_SETTYPOGRAPHYOPTIONS, TO_ADVANCEDTYPOGRAPHY, TO_ADVANCEDTYPOGRAPHY as isize);
        SendMessageW(source, WM_SETFONT, self.font.get() as usize, 1);
        apply_spell_check(source, self.session.borrow().preferences.spell_check);
        SetWindowSubclass(
            self.source.get(),
            Some(edit_proc),
            1,
            (self as *const Window) as usize,
        );
        DragAcceptFiles(self.source.get(), 1);
        SendMessageW(
            self.source.get(),
            EM_SETEVENTMASK,
            0,
            ENM_CHANGE | 0x0008_0000,
        );
        SendMessageW(source, EM_EXLIMITTEXT, 0, i32::MAX as isize);
        SendMessageW(source, EM_SETBKGNDCOLOR, 0, self.colors().canvas as isize);
        SendMessageW(source, EM_SETZOOM, self.zoom.get(), 100);
        self.style_editor(self.mode.get());
        true
    }

    unsafe fn layout(&self, parent: HWND) {
        let mut client = RECT::default();
        GetClientRect(parent, &mut client);
        let width = client.right.max(0);
        let fullscreen = self.fullscreen.get().is_some();
        let top = if fullscreen {
            0
        } else {
            self.scale(parent, 184)
        };
        let find_open = self.find_active.get();
        // Replace edits the Markdown, so it is offered where the Markdown is.
        let editing = matches!(self.mode.get(), Mode::Source | Mode::Split);
        let replace_open = find_open && editing && self.replace_shown.get();
        let s = |value: i32| self.scale(parent, value);
        let find_top = top;
        let band = if find_open { s(72) + if replace_open { s(48) } else { 0 } } else { 0 };
        let top = top + band;
        let height = (client.bottom - top).max(0);
        let left = ((width - s(900)) / 2).max(s(24));
        let right = width - left;
        // A floating card, as Linux: the find row, then Replace when open.
        let card_width = (right - left).min(s(760));
        let card = RECT {
            left: (width - card_width) / 2,
            top: find_top + s(6),
            right: (width + card_width) / 2,
            bottom: find_top + band - s(4),
        };
        let (pad, size, gap) = (s(11), s(40), s(6));
        let row = card.top + pad;
        let options = self.find_options.get();
        let mut x = card.right - pad;
        for &(id, _) in FIND_ACTIONS.iter().rev() {
            let shown = find_open
                && match id {
                    FIND_WORD => options.word,
                    FIND_REGEX => options.regex,
                    REPLACE_TOGGLE => editing,
                    _ => true,
                };
            let button = GetDlgItem(parent, id as i32);
            if shown {
                let wide = if id == FIND_STATUS { s(72) } else { size };
                x -= wide;
                MoveWindow(button, x, row, wide, size, 1);
                // A toggle's state can change without it moving.
                InvalidateRect(button, null(), 0);
                x -= gap;
            }
            ShowWindow(button, if shown { SW_SHOWNA } else { SW_HIDE });
        }
        let field_rect = RECT { left: card.left + pad, top: row, right: x - gap, bottom: row + size };
        let text_height = s(20);
        let place = |control: HWND, rect: RECT, shown: bool| {
            MoveWindow(
                control,
                rect.left + s(14),
                rect.top + (size - text_height) / 2,
                (rect.right - rect.left - s(28)).max(0),
                text_height,
                1,
            );
            ShowWindow(control, if shown { SW_SHOWNA } else { SW_HIDE });
        };
        place(GetDlgItem(parent, FIND_ENTRY as i32), field_rect, find_open);
        let replace_y = row + s(48);
        let mut x = card.right - pad;
        for &(id, _) in REPLACE_ACTIONS.iter().rev() {
            let button = GetDlgItem(parent, id as i32);
            let wide = if id == REPLACE_ALL { s(116) } else { s(96) };
            x -= wide;
            MoveWindow(button, x, replace_y, wide, size, 1);
            x -= gap;
            ShowWindow(button, if replace_open { SW_SHOWNA } else { SW_HIDE });
        }
        let replace_rect = RECT { left: card.left + pad, top: replace_y, right: x - gap, bottom: replace_y + size };
        place(GetDlgItem(parent, REPLACE_ENTRY as i32), replace_rect, replace_open);
        let band_rect = RECT { left: 0, top: find_top, right: width, bottom: find_top + band };
        self.find_rects.set(if find_open {
            [band_rect, card, field_rect, if replace_open { replace_rect } else { RECT::default() }]
        } else {
            [RECT::default(); 4]
        });
        InvalidateRect(parent, &band_rect, 1);
        let chrome_visibility = if fullscreen { SW_HIDE } else { SW_SHOWNA };
        MoveWindow(
            self.tabs.get(),
            self.scale(parent, 16),
            self.scale(parent, 68),
            (width - self.scale(parent, 32)).max(0),
            self.scale(parent, 48),
            1,
        );
        ShowWindow(self.tabs.get(), chrome_visibility);
        let folded = folded_tools(parent);
        for (&(id, _), &button) in TOOLBAR.iter().zip(self.buttons.borrow().iter()) {
            if folded.contains(&id) {
                ShowWindow(button, SW_HIDE);
                continue;
            }
            let (left, y, w, from_right) = match id {
                // With Agents and Share folded into ⋮, Find takes Share's place.
                FIND if !folded.is_empty() => (422, 12, 44, true),
                SIDEBAR => (12, 12, 44, false),
                WORKSPACE => (64, 12, 44, false),
                OPEN => (116, 12, 134, false),
                SAVE => (257, 12, 44, false),
                UNDO => (309, 12, 44, false),
                REDO => (361, 12, 44, false),
                FIND => (526, 12, 44, true),
                AGENTS => (474, 12, 44, true),
                SHARE => (422, 12, 44, true),
                MORE => (370, 12, 44, true),
                EXPORT_MENU => (318, 12, 106, true),
                SETTINGS => (204, 12, 44, true),
                MINIMIZE => (148, 12, 44, true),
                MAXIMIZE => (100, 12, 44, true),
                CLOSE_WINDOW => (52, 12, 44, true),
                LIVE => (16, 132, 64, false),
                SOURCE => (82, 132, 78, false),
                READ => (162, 132, 66, false),
                SPLIT => (230, 132, 64, false),
                ZOOM_SLIDER => (349, 128, 140, true),
                ZOOM_RESET => (200, 131, 90, true),
                FULLSCREEN => (105, 128, 44, true),
                CENTER_LOCK => (56, 128, 44, true),
                _ => continue,
            };
            let x = self.scale(parent, left);
            MoveWindow(
                button,
                if from_right { width - x } else { x },
                self.scale(parent, y),
                self.scale(parent, w),
                self.scale(
                    parent,
                    match id {
                        LIVE | SOURCE | READ | SPLIT => 36,
                        ZOOM_RESET => 38,
                        _ => 44,
                    },
                ),
                1,
            );
            ShowWindow(button, chrome_visibility);
        }
        let source = self.source.get();
        let anchor = if source.is_null() {
            0
        } else {
            visible_character(source)
        };
        let mode = self.mode.get();
        if fullscreen && self.study_shown.get() && self.study_slide.get().is_none() {
            MoveWindow(self.study.get(), 0, 0, width, self.scale(parent, 56), 1);
        }
        let show_tree =
            !fullscreen && self.sidebar_open.get() && self.session.borrow().workspace.is_some();
        let margin = self.scale(parent, 12);
        let sidebar = if show_tree {
            self.scale(parent, 213)
        } else {
            0
        };
        let slide = match self.sidebar_slide.get() {
            Some(start) if show_tree => {
                let t = (start.elapsed().as_secs_f32() / SIDEBAR_SECONDS).min(1.0);
                let eased = if self.session.borrow().preferences.expressive_motion {
                    let (c1, u) = (1.2_f32, t - 1.0);
                    1.0 + (c1 + 1.0) * u.powi(3) + c1 * u.powi(2)
                } else {
                    1.0 - (1.0 - t).powi(3)
                };
                ((eased - 1.0) * sidebar as f32).round() as i32
            }
            _ => 0,
        };
        MoveWindow(
            self.tree.get(),
            margin + slide,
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
        let source_width = if mode == Mode::Split {
            divider
        } else {
            section
        };
        MoveWindow(self.reader.get(), rx, top, rw, height, 1);
        ShowWindow(
            self.reader.get(),
            if matches!(mode, Mode::Live | Mode::Source) {
                SW_HIDE
            } else {
                SW_SHOW
            },
        );
        if source.is_null() {
            return;
        }
        MoveWindow(source, sidebar, top, source_width, height, 1);
        let mut rect = RECT::default();
        GetClientRect(source, &mut rect);
        let width = rect.right;
        let code = mode != Mode::Live;
        let side = if code {
            self.scale(parent, 24)
        } else {
            let percent = self.session.borrow().reading.normalized().width as i32;
            let column = ((width - self.scale(parent, 48)) * percent + 50) / 100;
            ((width - column.max(self.scale(parent, 240))) / 2).max(self.scale(parent, 8))
        }
        .min((width - 1).max(0) / 2);
        rect.left = side;
        rect.right -= side;
        rect.top = self
            .scale(parent, if code { 24 } else { 22 })
            .min(rect.bottom);
        SendMessageW(source, EM_SETRECTNP, 0, (&rect as *const RECT) as isize);
        ShowWindow(
            self.source.get(),
            if mode == Mode::Read { SW_HIDE } else { SW_SHOW },
        );
        if visible_character(source) != anchor {
            restore_character(source, anchor);
        }
    }

    unsafe fn tab_rects(&self, hwnd: HWND) -> (Vec<(usize, RECT)>, RECT) {
        let mut area = RECT::default();
        GetClientRect(hwnd, &mut area);
        let plus_width = self.scale(hwnd, 40);
        let gap = self.scale(hwnd, 4);
        let height = self.scale(hwnd, 40);
        let top = (area.bottom - height) / 2;
        let limit = (area.right - plus_width).max(0);
        let names = self.tab_names.borrow();
        let dc = GetDC(hwnd);
        let previous_font = SelectObject(dc, self.font.get());
        let widths = names
            .iter()
            .map(|name| {
                let mut size = SIZE::default();
                GetTextExtentPoint32W(
                    dc,
                    name.as_ptr(),
                    name.len().saturating_sub(1) as i32,
                    &mut size,
                );
                size.cx + self.scale(hwnd, 60 + 36) + 1
            })
            .collect::<Vec<_>>();
        SelectObject(dc, previous_font);
        ReleaseDC(hwnd, dc);
        let mut first = 0;
        let active = self.active.get();
        if let Some(before_active) = widths.get(..active) {
            let mut occupied: i32 = before_active.iter().map(|width| width + gap).sum();
            while first < active && occupied + self.scale(hwnd, 94) > limit {
                occupied -= widths[first] + gap;
                first += 1;
            }
        }
        let mut x = 0;
        let mut tabs = Vec::new();
        for (index, nominal) in widths.into_iter().enumerate().skip(first) {
            let width = nominal.min(limit - x);
            if width <= self.scale(hwnd, 42) {
                break;
            }
            tabs.push((
                index,
                RECT {
                    left: x,
                    top,
                    right: x + width,
                    bottom: top + height,
                },
            ));
            x += width + gap;
        }
        let plus = RECT {
            left: x.min(limit),
            top,
            right: (x + plus_width).min(area.right),
            bottom: top + height,
        };
        (tabs, plus)
    }

    unsafe fn draw_tabs(&self, hwnd: HWND, hdc: HDC) {
        let mut area = RECT::default();
        GetClientRect(hwnd, &mut area);
        let (tabs, plus) = self.tab_rects(hwnd);
        let colors = self.colors();
        let active = self.active.get();
        let focused = GetFocus() == hwnd;
        let painted = self
            .chrome
            .get_or_init(|| chrome::Canvas::new().ok())
            .as_ref()
            .is_some_and(|canvas| {
                canvas
                    .paint(hdc, area, colors.tabs, |canvas| {
                        if let Some((_, rect)) = tabs.iter().find(|(index, _)| *index == active) {
                            canvas.rounded(
                                *rect,
                                self.scale(hwnd, 18) as f32,
                                colors.secondary,
                                focused.then_some(colors.accent),
                            );
                        }
                    })
                    .is_ok()
            });
        if !painted {
            let brush = CreateSolidBrush(colors.tabs);
            FillRect(hdc, &area, brush);
            DeleteObject(brush);
        }
        let old = SelectObject(hdc, self.font.get());
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, colors.text);
        let padding = self.scale(hwnd, 30);
        let close_width = self.scale(hwnd, 36);
        let names = self.tab_names.borrow();
        for (index, rect) in tabs {
            let close = RECT {
                left: rect.right - close_width,
                ..rect
            };
            let padding = padding.min(((close.left - rect.left) - self.scale(hwnd, 16)).max(0) / 2);
            let name = RECT {
                left: rect.left + padding,
                right: close.left - padding,
                ..rect
            };
            SetTextColor(
                hdc,
                if index == active {
                    colors.on_secondary
                } else {
                    colors.text
                },
            );
            draw_tab_label(hdc, &names[index], name, DT_LEFT | DT_END_ELLIPSIS);
            if !self.draw_tab_icon(hwnd, hdc, Icon::Close, close, active == index) {
                draw_tab_label(hdc, &[0x00d7, 0], close, DT_CENTER);
            }
        }
        if !self.draw_tab_icon(hwnd, hdc, Icon::Add, plus, false) {
            draw_tab_label(hdc, &[0x002b, 0], plus, DT_CENTER);
        }
        SelectObject(hdc, old);
    }

    unsafe fn draw_tab_icon(
        &self,
        hwnd: HWND,
        hdc: HDC,
        icon: Icon,
        area: RECT,
        active: bool,
    ) -> bool {
        let colors = self.colors();
        let size = self.scale(hwnd, if matches!(icon, Icon::Add) { 18 } else { 16 });
        let left = (area.left + area.right - size) / 2;
        let top = (area.top + area.bottom - size) / 2;
        self.icons
            .borrow_mut()
            .draw(
                icon,
                hdc,
                left,
                top,
                size,
                colors.text,
                if active { colors.secondary } else { colors.tabs },
            )
            .is_some()
    }

    unsafe fn draw_button(&self, item: &DRAWITEMSTRUCT) {
        let id = item.CtlID as usize;
        let zoom;
        let find_status;
        let label: &str = match id {
            ZOOM_OUT => "−",
            ZOOM_IN => "+",
            ZOOM_RESET => {
                zoom = format!("{}%", self.zoom.get());
                &zoom
            }
            FULLSCREEN => "Fullscreen",
            FIND_STATUS => {
                find_status = self.find_status.borrow();
                &find_status
            }
            FIND_PREVIOUS => "˄",
            FIND_NEXT => "˅",
            FIND_CASE => "Match case",
            FIND_WORD => "Match whole word",
            FIND_REGEX => "Regular expression",
            REPLACE_TOGGLE => "Find and replace",
            FIND_CLOSE => "×",
            REPLACE_ONE => "Replace",
            REPLACE_ALL => "Replace all",
            _ => {
                let Some(&(_, name)) = TOOLBAR.iter().find(|&&(command, _)| command == id) else {
                    return;
                };
                name
            }
        };
        let label = crate::i18n::tr(label);
        let active = matches!(
            (id, self.mode.get()),
            (READ, Mode::Read) | (LIVE, Mode::Live) | (SOURCE, Mode::Source) | (SPLIT, Mode::Split)
        );
        let colors = self.colors();
        if id == ZOOM_SLIDER {
            self.draw_zoom(item, colors);
            return;
        }
        let options = self.find_options.get();
        let enabled = match id {
            FIND_CASE => options.case,
            FIND_WORD => options.word,
            FIND_REGEX => options.regex,
            REPLACE_TOGGLE => self.replace_shown.get(),
            _ => false,
        };
        let prominent = active || enabled || id == EXPORT_MENU;
        let in_find = FIND_ACTIONS.iter().chain(REPLACE_ACTIONS).any(|&(command, _)| command == id);
        // On the find card: round light buttons, as Linux; the count is bare.
        let background = if in_find { colors.surface } else { colors.surface_low };
        let rest = if in_find && id != FIND_STATUS { find_field(&colors) } else { background };
        let locked = id == CENTER_LOCK && self.session.borrow().center_lock.unwrap_or(true);
        let tonal = matches!(id, ZOOM_RESET | FULLSCREEN) || locked;
        let hovered = self.hovered.get() == id;
        let closing = id == CLOSE_WINDOW && hovered;
        let color = if closing {
            from_rgb(0xc42b1c)
        } else if prominent {
            if hovered {
                mix(colors.accent, colors.on_accent, 10)
            } else {
                colors.accent
            }
        } else if tonal {
            if hovered {
                mix(colors.secondary, colors.on_secondary, 8)
            } else {
                colors.secondary
            }
        } else if hovered && id != FIND_STATUS {
            mix(rest, colors.text, 9)
        } else if item.itemState & ODS_FOCUS != 0 && !in_find {
            colors.surface
        } else {
            rest
        };
        let mut rect = item.rcItem;
        let focused = item.itemState & ODS_FOCUS != 0;
        let painted = self
            .chrome
            .get_or_init(|| chrome::Canvas::new().ok())
            .as_ref()
            .is_some_and(|canvas| {
                canvas
                    .paint(item.hDC, rect, background, |canvas| {
                        let outline = if focused {
                            Some(colors.accent)
                        } else if id == FULLSCREEN || locked {
                            Some(colors.outline)
                        } else {
                            None
                        };
                        let radius = match id {
                            ZOOM_RESET => 12,
                            FULLSCREEN | CENTER_LOCK => 18,
                            _ => (rect.bottom - rect.top) / 2,
                        };
                        let radius = if matches!(id, ZOOM_RESET | FULLSCREEN | CENTER_LOCK) {
                            self.scale(item.hwndItem, radius)
                        } else {
                            radius
                        };
                        let pill = if active && self.mode_pop.get().is_some() {
                            // Grows from 70 % of the button, as the GTK switcher.
                            let scale = 0.7 + 0.3 * self.mode_scale();
                            let (w, h) = ((rect.right - rect.left) as f32, (rect.bottom - rect.top) as f32);
                            let (dx, dy) = ((w * (1.0 - scale) / 2.0).round() as i32, (h * (1.0 - scale) / 2.0).round() as i32);
                            RECT { left: rect.left + dx, top: rect.top + dy, right: rect.right - dx, bottom: rect.bottom - dy }
                        } else {
                            rect
                        };
                        let radius = radius.min((pill.bottom - pill.top) / 2);
                        canvas.rounded(pill, radius as f32, color, outline);
                    })
                    .is_ok()
            });
        if !painted {
            let brush = CreateSolidBrush(color);
            FillRect(item.hDC, &rect, brush);
            DeleteObject(brush);
        }
        let old_font = SelectObject(item.hDC, self.font.get());
        SetBkMode(item.hDC, TRANSPARENT as i32);
        let ink = if closing {
            from_rgb(0xffffff)
        } else if prominent {
            colors.on_accent
        } else if tonal {
            colors.on_secondary
        } else {
            colors.text
        };
        SetTextColor(item.hDC, ink);
        let icon = match id {
            SIDEBAR => Some(Icon::Sidebar),
            MINIMIZE => Some(Icon::Minimize),
            MAXIMIZE => Some(if IsZoomed(GetParent(item.hwndItem)) != 0 {
                Icon::Restore
            } else {
                Icon::Maximize
            }),
            CLOSE_WINDOW => Some(Icon::Close),
            UNDO => Some(Icon::Undo),
            REDO => Some(Icon::Redo),
            FIND => Some(Icon::Find),
            AGENTS => Some(Icon::Agents),
            SHARE => Some(Icon::Share),
            MORE => Some(Icon::More),
            FIND_CLOSE => Some(Icon::Close),
            FIND_CASE => Some(Icon::MatchCase),
            FIND_WORD => Some(Icon::WholeWord),
            FIND_REGEX => Some(Icon::Regex),
            REPLACE_TOGGLE => Some(Icon::FindReplace),
            FIND_PREVIOUS => Some(Icon::FindPrevious),
            FIND_NEXT => Some(Icon::FindNext),
            CENTER_LOCK => Some(if self.session.borrow().center_lock.unwrap_or(true) {
                Icon::Lock
            } else {
                Icon::Unlock
            }),
            WORKSPACE => Some(Icon::OpenFolder),
            OPEN => Some(Icon::OpenNote),
            SAVE => Some(Icon::Save),
            SETTINGS => Some(Icon::Settings),
            EXPORT_MENU => Some(Icon::Export),
            FULLSCREEN => Some(if self.fullscreen.get().is_some() {
                Icon::ExitFullscreen
            } else {
                Icon::Fullscreen
            }),
            _ => None,
        };
        let label_with_icon = matches!(id, OPEN | EXPORT_MENU);
        let wide_label = wide(label);
        let painted_icon = icon.is_some_and(|icon| {
            let size = self.scale(
                item.hwndItem,
                match id {
                    FULLSCREEN => 24,
                    MINIMIZE | MAXIMIZE | CLOSE_WINDOW => 18,
                    _ => 22,
                },
            );
            let gap = self.scale(item.hwndItem, 6);
            let left = if label_with_icon {
                let mut text_size = SIZE::default();
                GetTextExtentPoint32W(
                    item.hDC,
                    wide_label.as_ptr(),
                    wide_label.len() as i32 - 1,
                    &mut text_size,
                );
                (rect.left + rect.right - size - gap - text_size.cx) / 2
            } else {
                (rect.left + rect.right - size) / 2
            };
            let top = (rect.top + rect.bottom - size) / 2;
            if self
                .icons
                .borrow_mut()
                .draw(icon, item.hDC, left, top, size, ink, color)
                .is_none()
            {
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
        SelectObject(item.hDC, old_font);
    }

    unsafe fn draw_zoom(&self, item: &DRAWITEMSTRUCT, colors: Palette) {
        let Some(canvas) = self
            .chrome
            .get_or_init(|| chrome::Canvas::new().ok())
            .as_ref()
        else {
            return;
        };
        let hwnd = item.hwndItem;
        let rect = item.rcItem;
        let middle = (rect.top + rect.bottom) / 2;
        let half = self.scale(hwnd, 9);
        let width = (rect.right - rect.left).max(1);
        let pressed = self.zoom_drag.get();
        let handle_width = self.scale(hwnd, if pressed { 4 } else { 6 });
        let handle_height = self.scale(hwnd, if pressed { 38 } else { 32 });
        let position = (width - handle_width) * (self.zoom.get() as i32 - 40) / 260;
        let track = RECT {
            top: middle - half,
            bottom: middle + half,
            ..rect
        };
        let filled = width * (self.zoom.get() as i32 - 40) / 260 - self.scale(hwnd, 6);
        let focused = item.itemState & ODS_FOCUS != 0;
        let _ = canvas.paint(item.hDC, rect, colors.surface_low, |canvas| {
            canvas.pill(track, mix(colors.surface_low, colors.accent, 22), None);
            if filled > 0 {
                canvas.pill(
                    RECT {
                        right: rect.left + filled,
                        ..track
                    },
                    colors.accent,
                    None,
                );
            }
            let handle = RECT {
                left: rect.left + position,
                top: middle - handle_height / 2,
                right: rect.left + position + handle_width,
                bottom: middle + handle_height / 2,
            };
            if focused {
                let x = self.scale(hwnd, 4);
                let y = self.scale(hwnd, 2);
                canvas.pill(
                    RECT {
                        left: handle.left - x,
                        top: handle.top - y,
                        right: handle.right + x,
                        bottom: handle.bottom + y,
                    },
                    colors.surface_low,
                    Some(colors.text),
                );
            }
            canvas.pill(handle, colors.accent, None);
        });
    }

    unsafe fn dark_scheme(&self) -> bool {
        let session = self.session.borrow();
        let theme = if self.fullscreen.get().is_some() {
            session.fullscreen_theme
        } else {
            session.theme.unwrap_or_default()
        };
        match theme {
            Theme::System => system_dark(),
            Theme::Light => false,
            Theme::Dark | Theme::Black => true,
        }
    }

    fn colors(&self) -> Palette {
        self.palette.get()
    }

    unsafe fn scale(&self, hwnd: HWND, value: i32) -> i32 {
        value * (GetDpiForWindow(hwnd).max(96) as i32) / 96
    }

    unsafe fn show_settings(&self, hwnd: HWND) {
        let session = self.session.borrow();
        let appearance = settings::Values {
            theme: session.theme.unwrap_or_default(),
            fullscreen: session.fullscreen_theme,
            seed: session.seed,
            accent: accents::index(session.accent.as_deref(), session.seed),
            reading: session.reading.normalized(),
            preferences: session.preferences,
        };
        drop(session);
        let apply = |appearance: settings::Values| -> settings::Style {
            let mut session = self.session.borrow_mut();
            session.theme = Some(appearance.theme);
            session.fullscreen_theme = appearance.fullscreen;
            session.seed = appearance.seed;
            session.accent = Some(accents::SWATCHES[appearance.accent].0.to_owned());
            session.reading = appearance.reading;
            session.preferences = appearance.preferences;
            drop(session);
            crate::formulas::BREAK_EQUATIONS.store(
                appearance.preferences.break_equations,
                std::sync::atomic::Ordering::Relaxed,
            );
            crate::media::IMAGE_MODE.store(appearance.preferences.image_appearance, std::sync::atomic::Ordering::Relaxed);
            crate::media::SVG_MODE.store(appearance.preferences.svg_appearance, std::sync::atomic::Ordering::Relaxed);
            crate::media::WEB_PREVIEWS.store(appearance.preferences.web_previews, std::sync::atomic::Ordering::Relaxed);
            crate::chrome::STRONG_FOCUS.store(appearance.preferences.strong_focus, std::sync::atomic::Ordering::Relaxed);
            crate::accents::USE_IMPORTED.store(appearance.preferences.imported_theme, std::sync::atomic::Ordering::Relaxed);
            crate::live::GRAMMAR.store(appearance.preferences.grammar_check, std::sync::atomic::Ordering::Relaxed);
            read_surface::REFIT.store(appearance.preferences.refit_zoom_out, std::sync::atomic::Ordering::Relaxed);
            read_surface::TOUCHPAD_SPEED.store(appearance.preferences.touchpad_speed, std::sync::atomic::Ordering::Relaxed);
            apply_spell_check(self.source.get(), appearance.preferences.spell_check);
            crate::formulas::WRAP_POINTS.store(0, std::sync::atomic::Ordering::Relaxed);
            read_surface::reading(
                self.reader.get(),
                appearance.reading,
                appearance.preferences.reduce_motion,
            );
            self.apply_theme(hwnd);
            self.highlight_reader();
            if matches!(self.mode.get(), Mode::Read | Mode::Split) {
                self.render();
            }
            self.settings_style()
        };
        settings::open(hwnd, appearance, self.settings_style(), &apply);
    }

    /// The Settings sheet's colors, from the current palette.
    unsafe fn settings_style(&self) -> settings::Style {
        let colors = self.colors();
        // GTK's sheet sits on the paper color; rows are derived from it.
        settings::Style {
            background: colors.canvas,
            card: colors.surface,
            text: colors.text,
            accent: colors.accent,
            on_accent: colors.on_accent,
            secondary: colors.secondary,
            on_secondary: colors.on_secondary,
            dark: self.dark_scheme(),
            system: system_accent(),
            font: self.font.get(),
        }
    }

    unsafe fn apply_theme(&self, hwnd: HWND) {
        let session = self.session.borrow();
        let fullscreen = self.fullscreen.get().is_some();
        let theme = if fullscreen {
            session.fullscreen_theme
        } else {
            session.theme.unwrap_or_default()
        };
        let dark_theme = match theme {
            Theme::System => system_dark(),
            Theme::Light => false,
            Theme::Dark | Theme::Black => true,
        };
        let dark = i32::from(dark_theme);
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
        let scheme = match theme {
            Theme::Black => Palette {
                canvas: from_rgb(0x080808),
                tabs: from_rgb(0x0c0c0c),
                surface: from_rgb(0x1c1c1c),
                surface_low: from_rgb(0x101010),
                text: from_rgb(0xe5e5e5),
                accent: from_rgb(0xd4d4d4),
                on_accent: from_rgb(0x151515),
                outline: from_rgb(0x454545),
                muted: from_rgb(0xa8a8a8),
                secondary: from_rgb(0x2b2b2b),
                on_secondary: from_rgb(0xe5e5e5),
                tertiary: from_rgb(0xbdbdbd),
                backdrop: accents::Backdrop::Plain,
            },
            _ => palette_from(accents::roles(
                accents::index(session.accent.as_deref(), session.seed),
                session.seed,
                system_accent(),
                dark_theme,
            )),
        };
        self.palette.set(if high_contrast {
            Palette {
                canvas: GetSysColor(COLOR_WINDOW),
                tabs: GetSysColor(COLOR_WINDOW),
                surface: GetSysColor(COLOR_BTNFACE),
                surface_low: GetSysColor(COLOR_WINDOW),
                text: GetSysColor(COLOR_WINDOWTEXT),
                accent: GetSysColor(COLOR_HIGHLIGHT),
                on_accent: GetSysColor(COLOR_HIGHLIGHTTEXT),
                outline: GetSysColor(COLOR_WINDOWTEXT),
                muted: GetSysColor(COLOR_WINDOWTEXT),
                secondary: GetSysColor(COLOR_HIGHLIGHT),
                on_secondary: GetSysColor(COLOR_HIGHLIGHTTEXT),
                tertiary: GetSysColor(COLOR_HOTLIGHT),
                backdrop: accents::Backdrop::Plain,
            }
        } else {
            scheme
        });
        drop(session);
        let palette = self.colors();
        if let Ok(mut colors) = crate::notice::COLORS.lock() {
            *colors = Some(crate::notice::Colors {
                background: palette.surface_low,
                text: palette.text,
                accent: palette.accent,
                on_accent: palette.on_accent,
                button: palette.surface,
                font: self.font.get() as isize,
            });
        }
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
        let corners = if fullscreen {
            DWMWCP_DONOTROUND
        } else {
            DWMWCP_ROUND
        };
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corners as *const i32).cast(),
            4,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&mica as *const i32).cast(),
            4,
        );
        let colors = self.colors();
        let brush = self
            .find_background
            .replace(CreateSolidBrush(find_field(&colors)));
        if !brush.is_null() {
            DeleteObject(brush);
        }
        sidebar::theme(self.tree.get(), self.sidebar_colors(), self.font.get());
        SendMessageW(
            self.source.get(),
            EM_SETBKGNDCOLOR,
            0,
            colors.canvas as isize,
        );
        read_surface::theme(self.reader.get(), self.reader_colors());
        self.style_editor(self.mode.get());
        self.refresh_live(true);
        InvalidateRect(hwnd, null(), 1);
        InvalidateRect(self.tabs.get(), null(), 1);
        for &button in self.buttons.borrow().iter() {
            InvalidateRect(button, null(), 1);
        }
    }

    /// A cloud tunnel serves the folder it was started for; a new workspace
    /// ends it, so the old connector URL stops reaching the old folder.
    fn change_workspace(&self, path: PathBuf) {
        let changed = self.session.borrow().workspace.as_deref() != Some(path.as_path());
        if changed {
            self.cloud.replace(None);
        }
        if let Ok(mut folder) = read_surface::WORKSPACE_DIR.lock() {
            *folder = Some(path.clone());
        }
        self.session.borrow_mut().workspace = Some(path);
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
        sidebar::install(self.tree.get(), root);
    }

    fn sidebar_colors(&self) -> sidebar::Colors {
        let colors = self.colors();
        sidebar::Colors {
            background: colors.canvas,
            surface: colors.surface,
            text: colors.text,
            accent: colors.accent,
            secondary: colors.secondary,
            on_secondary: colors.on_secondary,
            tertiary: colors.tertiary,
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

    /// Every line of the workspace's notes in a picker that matches text
    /// as typed; the chosen note opens with the match shown, as GTK's search.
    unsafe fn search_folder(&self, parent: HWND) {
        let notes = self
            .session
            .borrow()
            .workspace
            .clone()
            .map(|root| folder_notes(&root))
            .unwrap_or_default();
        if notes.is_empty() {
            message(parent, "Open a folder to search its notes.", MB_OK);
            return;
        }
        let mut lines: Vec<(usize, String)> = Vec::new();
        'notes: for (index, path) in notes.iter().enumerate() {
            let Some(text) = std::fs::metadata(path)
                .ok()
                .filter(|meta| meta.len() <= 4 * 1024 * 1024)
                // Portable notes are compressed: decode them, as opening does.
                .and_then(|_| crate::storage::OpenNote::open(path).ok())
                .map(|note| note.markdown().to_owned())
            else {
                continue;
            };
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            for line in text.lines().map(str::trim).filter(|line| line.chars().count() > 1) {
                let snippet: String = line.chars().take(140).collect();
                lines.push((index, format!("{name}  ·  {snippet}")));
                if lines.len() >= 50_000 {
                    break 'notes;
                }
            }
        }
        let labels: Vec<&str> = lines.iter().map(|(_, label)| label.as_str()).collect();
        let colors = self.colors();
        let Some(chosen) = picker::search(parent, &labels, colors.canvas, colors.text) else {
            return;
        };
        let query = picker::last_query();
        let Some(path) = lines.get(chosen).and_then(|(note, _)| notes.get(*note)) else {
            return;
        };
        self.open(parent, path.clone());
        let field = GetDlgItem(parent, FIND_ENTRY as i32);
        SetWindowTextW(field, wide(&query).as_ptr());
        self.open_find(parent);
    }

    unsafe fn quick_switcher(&self, parent: HWND) {
        let session = self.session.borrow();
        let mut seen = std::collections::HashSet::new();
        let notes: Vec<_> = self
            .document_paths()
            .into_iter()
            .chain(session.recent.iter().cloned())
            .chain(sidebar::notes(self.tree.get()))
            .filter(|path| seen.insert(path.clone()))
            .collect();
        let names: Vec<_> = notes
            .iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                let folder = path.parent().unwrap_or(Path::new(""));
                let folder = session
                    .workspace
                    .as_deref()
                    .and_then(|root| folder.strip_prefix(root).ok())
                    .unwrap_or(folder);
                // Long-path folders read as plain paths (no \\?\ prefix).
                let folder = folder.display().to_string();
                let folder = folder.strip_prefix(r"\\?\").unwrap_or(&folder);
                if folder.is_empty() {
                    name.into_owned()
                } else {
                    format!("{name}   {folder}")
                }
            })
            .collect();
        drop(session);
        let labels: Vec<_> = names
            .iter()
            .map(String::as_str)
            .chain(PALETTE_COMMANDS.iter().map(|entry| entry.1))
            .collect();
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
        // A second window keeps the first window's tabs for the next start.
        if !extra_window() {
            session.paths = self.document_paths();
        }
        let active = self.document.borrow();
        if !extra_window() {
            session.active = active.path().map(Path::to_owned);
        }
        session.modes = self
            .inactive
            .borrow()
            .iter()
            .filter_map(|note| Some((note.path()?.to_owned(), note.mode)))
            .chain(active.path().map(|path| (path.to_owned(), self.mode.get())))
            .collect();
        {
            let mut drafts = std::collections::BTreeMap::new();
            let mut untitled = 0;
            let mut keep = |path: Option<&Path>, text: String| {
                let key = path.map_or_else(|| { untitled += 1; format!("untitled:{untitled}") }, |path| path.display().to_string());
                drafts.insert(key, text);
            };
            if active.dirty {
                keep(active.path(), unsafe { self.source_text() });
            }
            for note in self.inactive.borrow().iter().filter(|note| note.dirty) {
                if let Some(text) = &note.draft {
                    keep(note.path(), text.clone());
                }
            }
            if extra_window() {
                // Its own file: the session's drafts are the first window's.
                crate::window_drafts::write(path, std::process::id(), &drafts)?;
            } else {
                session.drafts = drafts;
            }
        }
        session.new_note_folder = crate::session::NEW_NOTE_FOLDER.lock().ok().and_then(|folder| folder.clone());
        if let Some(choice) = crate::fonts::CHOSEN.lock().ok().and_then(|mut chosen| chosen.take()) {
            session.reading_font = choice;
        }
        if session.preferences.restore_positions {
            let current = active.path().map(|path| {
                let reader = if matches!(self.mode.get(), Mode::Read | Mode::Split) {
                    unsafe { read_surface::anchor(self.reader.get()) }
                } else {
                    active.reader_anchor
                };
                let source = if self.source_loaded.get() {
                    unsafe { visible_character(self.source.get()) }
                } else {
                    active.source_anchor
                };
                (path.to_owned(), (reader, source))
            });
            let inactive = self.inactive.borrow();
            let others = inactive
                .iter()
                .filter_map(|note| Some((note.path()?.to_owned(), (note.reader_anchor, note.source_anchor))));
            for (path, position) in others.chain(current) {
                session.positions.insert(path, position);
            }
            while session.positions.len() > 300 {
                let first = session.positions.keys().next().cloned();
                first.map(|key| session.positions.remove(&key));
            }
        }
        session.write(path)
    }

    unsafe fn refresh_tabs(&self, parent: HWND) {
        let inactive = self.inactive.borrow();
        let current = self.document.borrow();
        let mut names: Vec<_> = inactive.iter().map(|doc| wide(&label(doc))).collect();
        names.insert(self.active.get(), wide(&label(&current)));
        self.tab_names.replace(names);
        InvalidateRect(self.tabs.get(), null(), 0);
        self.title(parent);
    }

    /// The find card, painted behind its fields and buttons.
    unsafe fn paint_find(&self, parent: HWND, hdc: HDC) {
        let [band, card, field, replace] = self.find_rects.get();
        if !self.find_active.get() || band.bottom <= band.top {
            return;
        }
        let colors = self.colors();
        let focus = GetFocus();
        let radius = self.scale(parent, 22) as f32;
        let corner = self.scale(parent, 12) as f32;
        let fill = find_field(&colors);
        let painted = self
            .chrome
            .get_or_init(|| chrome::Canvas::new().ok())
            .as_ref()
            .is_some_and(|canvas| {
                canvas
                    .paint(hdc, band, colors.canvas, |canvas| {
                        canvas.rounded(card, radius, colors.surface, Some(mix(colors.surface, colors.outline, 30)));
                        for (rect, id) in [(field, FIND_ENTRY), (replace, REPLACE_ENTRY)] {
                            if rect.right > rect.left {
                                let focused = focus == GetDlgItem(parent, id as i32);
                                let outline = if focused { colors.accent } else { mix(fill, colors.outline, 45) };
                                canvas.rounded(rect, corner, fill, Some(outline));
                            }
                        }
                    })
                    .is_ok()
            });
        if !painted {
            let brush = CreateSolidBrush(colors.surface);
            FillRect(hdc, &card, brush);
            DeleteObject(brush);
        }
    }

    /// The Source editor's Text Object Model document.
    unsafe fn text_document(&self) -> Option<windows::Win32::UI::Controls::RichEdit::ITextDocument> {
        use windows::core::Interface;
        const EM_GETOLEINTERFACE: u32 = WM_USER + 60;
        let mut raw: *mut core::ffi::c_void = null_mut();
        SendMessageW(self.source.get(), EM_GETOLEINTERFACE, 0, &mut raw as *mut _ as isize);
        (!raw.is_null())
            .then(|| windows::core::IUnknown::from_raw(raw))
            .and_then(|unknown| unknown.cast::<windows::Win32::UI::Controls::RichEdit::ITextDocument>().ok())
    }

    /// A quiet wash behind every find match in Source (the active one is
    /// the selection), kept out of the undo history; empty clears it.
    unsafe fn wash_source(&self, ranges: &[std::ops::Range<u32>], active: Option<usize>) {
        use windows::Win32::UI::Controls::RichEdit::{tomAutoColor, tomResume, tomSuspend};
        thread_local!(static WASHED: Cell<bool> = const { Cell::new(false) });
        if ranges.is_empty() && !WASHED.get() {
            return;
        }
        let Some(document) = self.text_document() else { return };
        let populating = self.populating.replace(true);
        let _ = document.Undo(tomSuspend.0);
        if WASHED.get() {
            if let Ok(font) = document.Range(0, i32::MAX).and_then(|all| all.GetFont()) {
                let _ = font.SetBackColor(tomAutoColor.0);
            }
        }
        let colors = self.colors();
        let tint = |amount: f32| {
            let mix = |shift: u32| {
                let channel = |color: u32| ((color >> shift) & 0xff) as f32;
                ((channel(colors.canvas) * (1.0 - amount) + channel(colors.accent) * amount).round() as u32) << shift
            };
            (mix(0) | mix(8) | mix(16)) as i32
        };
        // The current match stands out as Read shows it; the rest are quieter.
        let (wash, current) = (tint(0.16), tint(0.42));
        for (index, range) in ranges.iter().enumerate().take(5_000) {
            if let Ok(font) = document.Range(range.start as i32, range.end as i32).and_then(|found| found.GetFont()) {
                let _ = font.SetBackColor(if Some(index) == active { current } else { wash });
            }
        }
        WASHED.set(!ranges.is_empty());
        let _ = document.Undo(tomResume.0);
        self.populating.set(populating);
    }

    /// Put back unsaved text from the last run (a crash included): over
    /// its note when the file still differs, or as a new untitled tab.
    unsafe fn restore_drafts(&self, parent: HWND, drafts: std::collections::BTreeMap<String, String>) {
        if drafts.is_empty() {
            return;
        }
        self.stash();
        let apply = |doc: &mut Document| {
            let Some(path) = doc.path() else { return };
            if let Some(text) = drafts.get(&path.display().to_string()) {
                if doc.file.as_ref().is_none_or(|file| file.markdown() != text) {
                    doc.draft = Some(text.clone());
                    doc.dirty = true;
                }
            }
        };
        apply(&mut self.document.borrow_mut());
        self.inactive.borrow_mut().iter_mut().for_each(apply);
        for (key, text) in drafts.iter().filter(|(key, _)| key.starts_with("untitled:")) {
            let _ = key;
            self.inactive.borrow_mut().push(Document {
                mode: Mode::Live,
                draft: Some(text.clone()),
                dirty: true,
                ..Default::default()
            });
        }
        self.activate(parent);
    }

    unsafe fn stash(&self) {
        self.settle();
        let draft = self.document.borrow().dirty.then(|| self.source_text());
        let mut document = self.document.borrow_mut();
        if let Some(draft) = draft {
            document.draft = Some(draft);
        }
        if matches!(self.mode.get(), Mode::Read | Mode::Split) {
            document.reader_anchor = read_surface::anchor(self.reader.get());
        }
        if self.source_loaded.get() {
            document.source_anchor = visible_character(self.source.get());
        }
        document.mode = self.mode.get();
    }

    unsafe fn activate(&self, parent: HWND) {
        let mode = self.document.borrow().mode;
        if self.source_loaded.get() {
            self.set_editor_text(windows_sys::w!(""));
            self.source_loaded.set(false);
        }
        read_surface::clear(self.reader.get());
        self.show_mode(parent, mode);
        self.refresh_tabs(parent);
    }

    unsafe fn set_editor_text(&self, text: *const u16) {
        self.populating.set(true);
        let source = self.source.get();
        SendMessageW(source, EM_SETSEL, 0, -1);
        SendMessageW(source, EM_REPLACESEL, 0, text as isize);
        SendMessageW(source, EM_SETSEL, 0, 0);
        self.hang_paragraphs(None);
        SendMessageW(source, EM_EMPTYUNDOBUFFER, 0, 0);
        self.populating.set(false);
        if let Ok(mut document) = self.document.try_borrow_mut() {
            document.native_from = document.history.len();
            if document.settled.is_none() {
                document.settled = Some(document.text().replace("\r\n", "\n").replace('\r', "\n"));
            }
        }
    }

    /// Record a pause in typing in this tab's history.
    unsafe fn settle(&self) {
        if !self.source_loaded.get() {
            return;
        }
        let now = self.source_text();
        let mut document = self.document.borrow_mut();
        match document.settled.replace(now.clone()) {
            Some(before) if before != now => {
                document.history.push(before);
                document.future.clear();
                if document.history.len() > 100 {
                    document.history.remove(0);
                    document.native_from = document.native_from.saturating_sub(1);
                }
            }
            _ => {}
        }
    }

    /// Ctrl+Z / Ctrl+Y: the editor's own undo first; past what it holds
    /// (after a tab switch or reload), this tab's history.
    unsafe fn undo_redo(&self, undo: bool) -> bool {
        const EM_CANUNDO: u32 = 0x00C6;
        const EM_CANREDO: u32 = WM_USER + 85;
        let source = self.source.get();
        let native = if undo { EM_CANUNDO } else { EM_CANREDO };
        if SendMessageW(source, native, 0, 0) != 0 {
            return SendMessageW(source, if undo { EM_UNDO } else { EM_REDO }, 0, 0) != 0;
        }
        self.settle();
        let now = self.source_text();
        let target = {
            let mut document = self.document.borrow_mut();
            if undo {
                let floor = document.native_from;
                document.history.truncate(floor);
                let target = document.history.pop();
                if target.is_some() {
                    document.future.push(now);
                }
                target
            } else {
                let target = document.future.pop();
                if target.is_some() {
                    document.history.push(now);
                }
                target
            }
        };
        let Some(target) = target else { return false };
        SendMessageW(source, EM_SETSEL, 0, -1);
        SendMessageW(source, EM_REPLACESEL, 1, wide(&target).as_ptr() as isize);
        SendMessageW(source, EM_EMPTYUNDOBUFFER, 0, 0);
        self.hang_paragraphs(None);
        let mut document = self.document.borrow_mut();
        document.settled = Some(target);
        document.native_from = document.history.len();
        true
    }

    /// Wrapped list and quote lines continue under their text, not under
    /// the marker, as GTK and Android show Source: each paragraph's hanging
    /// indent is the measured width of its `- `, `1. `, `> ` or `- [ ] `.
    /// With `near`, only the paragraphs around that character (typing);
    /// a paragraph whose indent is already right is left alone, so typing
    /// adds no invisible undo steps.
    unsafe fn hang_paragraphs(&self, near: Option<usize>) {
        use windows::Win32::UI::Controls::RichEdit::{PARAFORMAT2, PFM_OFFSET};
        const EM_SETPARAFORMAT: u32 = WM_USER + 71;
        const EM_GETPARAFORMAT: u32 = WM_USER + 61;
        const EM_POSFROMCHAR: u32 = 0x00D6;
        static PREFIX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let prefix = PREFIX.get_or_init(|| {
            regex::Regex::new(r"^[ \t]*(?:(?:>[ \t]?)|(?:[-*+][ \t]+(?:\[[ xX]\][ \t]+)?)|(?:\d{1,9}[.)][ \t]+))*").unwrap()
        });
        let source = self.source.get();
        // Indents are layout, not edits: keep them out of the undo history.
        let document = self.text_document();
        if let Some(document) = &document {
            let _ = document.Undo(windows::Win32::UI::Controls::RichEdit::tomSuspend.0);
        }
        let text = self.source_text();
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(source).max(96) as i32;
        let (mut from, mut to) = (0u32, 0u32);
        SendMessageW(source, EM_GETSEL, &mut from as *mut u32 as usize, &mut to as *mut u32 as isize);
        let populating = self.populating.replace(true);
        if near.is_none() {
            SendMessageW(source, WM_SETREDRAW, 0, 0);
        }
        let x_at = |index: usize| {
            let mut point = POINT::default();
            SendMessageW(source, EM_POSFROMCHAR, &mut point as *mut POINT as usize, index as isize);
            point.x
        };
        let lines: Vec<&str> = text.split('\n').map(|line| line.trim_end_matches('\r')).collect();
        // Typing touches the caret's paragraph and the one before it (Enter).
        let caret_line = near.map(|at| {
            let mut start = 0;
            lines.iter().position(|line| {
                start += line.encode_utf16().count() + 1;
                at < start
            }).unwrap_or(lines.len().saturating_sub(1))
        });
        let mut start = 0usize;
        for (index, line) in lines.iter().enumerate() {
            let length = line.encode_utf16().count();
            let wanted = caret_line.is_none_or(|at| index + 1 >= at && index <= at);
            if wanted {
                let marker = prefix.find(line).map_or(0, |found| line[..found.end()].encode_utf16().count());
                let offset = if marker == 0 || marker == length {
                    0
                } else {
                    (x_at(start + marker) - x_at(start)).max(0) * 1440 / dpi
                };
                let mut current = PARAFORMAT2::default();
                current.Base.cbSize = std::mem::size_of::<PARAFORMAT2>() as u32;
                SendMessageW(source, EM_SETSEL, start, start as isize);
                SendMessageW(source, EM_GETPARAFORMAT, 0, &mut current as *mut PARAFORMAT2 as isize);
                if (current.Base.dxOffset - offset).abs() > 15 {
                    let mut format = PARAFORMAT2::default();
                    format.Base.cbSize = std::mem::size_of::<PARAFORMAT2>() as u32;
                    format.Base.dwMask = PFM_OFFSET;
                    format.Base.dxOffset = offset;
                    SendMessageW(source, EM_SETPARAFORMAT, 0, &format as *const PARAFORMAT2 as isize);
                }
            }
            start += length + 1;
        }
        SendMessageW(source, EM_SETSEL, from as usize, to as isize);
        if near.is_none() {
            SendMessageW(source, WM_SETREDRAW, 1, 0);
            InvalidateRect(source, null(), 1);
        }
        if let Some(document) = &document {
            let _ = document.Undo(windows::Win32::UI::Controls::RichEdit::tomResume.0);
        }
        self.populating.set(populating);
    }

    unsafe fn load_editor(&self) -> bool {
        let parent = GetParent(self.reader.get());
        if self.source.get().is_null() && !self.create_editor(parent) {
            message(
                parent,
                "Windows could not start the note editor.",
                MB_OK | MB_ICONERROR,
            );
            return false;
        }
        if !self.source_loaded.get() {
            let text = wide(self.document.borrow().text());
            self.set_editor_text(text.as_ptr());
            self.source_loaded.set(true);
            restore_character(self.source.get(), self.document.borrow().source_anchor);
        }
        true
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

    unsafe fn open_find(&self, parent: HWND) {
        self.find_active.set(true);
        self.layout(parent);
        let field = GetDlgItem(parent, FIND_ENTRY as i32);
        SetFocus(field);
        SendMessageW(field, EM_SETSEL, 0, -1);
        self.update_find(parent, 0);
    }

    unsafe fn close_find(&self, parent: HWND) {
        self.find_active.set(false);
        read_surface::show_match(self.reader.get(), None, Vec::new());
        self.wash_source(&[], None);
        self.layout(parent);
        SetFocus(if self.mode.get() == Mode::Read {
            self.reader.get()
        } else {
            self.source.get()
        });
    }

    unsafe fn update_find(&self, parent: HWND, movement: i32) {
        if !self.find_active.get() {
            return;
        }
        let field = GetDlgItem(parent, FIND_ENTRY as i32);
        let mut buffer = [0u16; 257];
        let len = GetWindowTextW(field, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
        let query = String::from_utf16_lossy(&buffer[..len]);
        let in_reader = self.mode.get() == Mode::Read;
        let mut reader_matches = Vec::new();
        let mut source_matches = Vec::new();
        let search =
            (!query.trim().is_empty()).then(|| find::Search::new(&query, self.find_options.get()));
        let mut loose = false;
        if let Some(Ok(search)) = &search {
            if in_reader {
                reader_matches = read_surface::find_matches(self.reader.get(), search, false);
                if reader_matches.is_empty() && !self.find_options.get().regex {
                    reader_matches = read_surface::find_matches(self.reader.get(), search, true);
                    loose = !reader_matches.is_empty();
                }
            } else {
                let source = self.source_text();
                source_matches = search.matches(&source, false);
                if source_matches.is_empty() && !self.find_options.get().regex {
                    source_matches = search.matches(&source, true);
                    loose = !source_matches.is_empty();
                }
            }
        }
        let count = reader_matches.len() + source_matches.len();
        let index = if count == 0 {
            0
        } else if movement == 0 {
            // Typing keeps the search where the reader is: in the editor,
            // the first match at or after the selection (the match being
            // grown); in Read, the match shown before, if it still exists.
            if in_reader {
                self.find_index.get().min(count - 1)
            } else {
                let mut caret = 0u32;
                SendMessageW(self.source.get(), EM_GETSEL, &mut caret as *mut u32 as usize, 0);
                source_matches.iter().position(|range| range.start >= caret).unwrap_or(0)
            }
        } else {
            (self.find_index.get() as i32 + movement).rem_euclid(count as i32) as usize
        };
        self.find_index.set(index);
        if in_reader {
            read_surface::show_match(self.reader.get(), reader_matches.get(index).cloned(), reader_matches.clone());
        } else if let Some(range) = source_matches.get(index) {
            self.wash_source(&source_matches, Some(index));
            let source = self.source.get();
            SendMessageW(source, EM_SETSEL, range.start as usize, range.end as isize);
            SendMessageW(source, EM_SCROLLCARET, 0, 0);
            self.highlight_reader();
        } else {
            self.wash_source(&[], None);
        }
        self.find_status.replace(if loose {
            format!("{} / {count} close", index + 1)
        } else if count != 0 {
            format!("{} / {count}", index + 1)
        } else if search.as_ref().is_some_and(Result::is_err) {
            "Invalid pattern".into()
        } else if search.is_some() {
            "No matches".into()
        } else {
            String::new()
        });
        InvalidateRect(GetDlgItem(parent, FIND_STATUS as i32), null(), 0);
    }

    /// Replace the current match (then go to the next) or every match, in
    /// the Markdown, as one undoable edit.
    unsafe fn replace_found(&self, parent: HWND, all: bool) {
        if !matches!(self.mode.get(), Mode::Source | Mode::Split) {
            return;
        }
        let read = |id: usize| {
            let mut buffer = [0u16; 257];
            let len = GetWindowTextW(GetDlgItem(parent, id as i32), buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
            String::from_utf16_lossy(&buffer[..len])
        };
        let (query, with) = (read(FIND_ENTRY), read(REPLACE_ENTRY));
        let options = self.find_options.get();
        let Some(Ok(search)) = (!query.is_empty()).then(|| find::Search::new(&query, options)) else {
            return;
        };
        let source = self.source_text();
        let editor = self.source.get();
        if all {
            let (text, count) = search.replace_all(&source, &with, options.regex);
            if count == 0 {
                return;
            }
            SendMessageW(editor, EM_SETSEL, 0, -1);
            SendMessageW(editor, EM_REPLACESEL, 1, wide(&text).as_ptr() as isize);
            self.hang_paragraphs(None);
            self.find_index.set(0);
            self.update_find(parent, 0);
            self.find_status.replace(crate::i18n::tr("Replaced {count}").replace("{count}", &count.to_string()));
            InvalidateRect(GetDlgItem(parent, FIND_STATUS as i32), null(), 0);
            return;
        }
        let matches = search.matches(&source, false);
        let Some(range) = matches.get(self.find_index.get().min(matches.len().saturating_sub(1))).cloned() else {
            return;
        };
        let units: Vec<u16> = source.encode_utf16().collect();
        let matched = String::from_utf16_lossy(&units[range.start as usize..range.end as usize]);
        let replacement = search.replacement(&matched, &with, options.regex);
        SendMessageW(editor, EM_SETSEL, range.start as usize, range.end as isize);
        SendMessageW(editor, EM_REPLACESEL, 1, wide(&replacement).as_ptr() as isize);
        // The next match now sits at the same index (update_find steps by one).
        let at = self.find_index.get().min(matches.len() - 1);
        self.find_index.set(at.wrapping_sub(1));
        self.update_find(parent, 1);
    }

    unsafe fn new_tab(&self, parent: HWND) {
        if self.document.borrow().path().is_none() && !self.document.borrow().dirty {
            self.show_mode(parent, Mode::Live);
            return;
        }
        self.stash();
        let mut inactive = self.inactive.borrow_mut();
        inactive.insert(
            self.active.get(),
            self.document.replace(Document {
                mode: Mode::Live,
                ..Default::default()
            }),
        );
        self.active.set(inactive.len());
        drop(inactive);
        self.activate(parent);
    }

    unsafe fn close_tab_at(&self, parent: HWND, requested: usize) {
        let active = self.active.get();
        if active == requested {
            self.close_tab(parent);
            return;
        }
        let index = requested - usize::from(requested > active);
        let dirty = self
            .inactive
            .borrow()
            .get(index)
            .is_some_and(|doc| doc.dirty);
        if dirty
            && message(
                parent,
                "Close this tab and discard its unsaved edits?",
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) != IDYES
        {
            return;
        }
        self.inactive.borrow_mut().remove(index);
        if requested < active {
            self.active.set(active - 1);
        }
        self.refresh_tabs(parent);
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
        let (reader_anchor, source_anchor) = {
            let session = self.session.borrow();
            session
                .preferences
                .restore_positions
                .then(|| session.positions.get(&file.path).copied())
                .flatten()
                .unwrap_or_default()
        };
        let old = self.document.replace(Document {
            mode,
            file: Some(file),
            reader_anchor,
            source_anchor,
            ..Default::default()
        });
        if old.file.is_some() || old.dirty {
            let mut inactive = self.inactive.borrow_mut();
            inactive.insert(self.active.get(), old);
            self.active.set(inactive.len());
        }
        self.activate(parent);
    }

    /// Coming back to the window: a note another program changed reloads
    /// when it has no unsaved edits (as Android does); with edits, it says
    /// so once and keeps them (saving then asks for Save As).
    unsafe fn check_disk(&self, parent: HWND) {
        let (path, dirty) = {
            let document = self.document.borrow();
            match document.file.as_ref() {
                Some(file) if file.changed_on_disk() => (file.path.clone(), document.dirty),
                _ => return,
            }
        };
        if dirty {
            if !self.disk_notice.replace(true) {
                message(
                    parent,
                    "This note changed on disk. Your unsaved edits are kept here; use Save As to keep both versions.",
                    MB_OK | MB_ICONWARNING,
                );
            }
            return;
        }
        let Ok(file) = OpenNote::open(&path) else { return };
        {
            let mut document = self.document.borrow_mut();
            document.file = Some(file);
            document.draft = None;
        }
        self.disk_notice.set(false);
        self.activate(parent);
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
        let live = self.bridge.borrow().is_some();
        let mut choices = vec![
            "Copy local MCP configuration",
            "Export agent skill ZIP",
            if running {
                "Copy cloud connector URL"
            } else {
                "Start cloud MCP"
            },
        ];
        if running {
            choices.push("Stop cloud MCP");
        }
        choices.push(if live {
            "Turn off live agent access"
        } else {
            "Turn on live agent access (agents read, edit and see open notes)"
        });
        let Some(action) = picker::choose(parent, "AI agents", "", &choices) else {
            return;
        };
        if action == choices.len() - 1 {
            self.session.borrow_mut().live_agents = !live;
            self.live_agents(parent);
            let _ = self.persist();
            return;
        }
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
            let Some(path) = file_dialog(parent, true, "Reze skill ZIP\0*.zip\0\0", "zip") else {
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
                "The shared Reze agent CLI is missing beside this app.",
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

    /// Start or stop the live bridge to match the setting.
    unsafe fn live_agents(&self, hwnd: HWND) {
        let on = self.session.borrow().live_agents;
        if on == self.bridge.borrow().is_some() {
            return;
        }
        if !on {
            self.bridge.replace(None);
            return;
        }
        match crate::bridge::start(hwnd, AGENT_REQUEST) {
            Ok(bridge) => {
                self.bridge.replace(Some(bridge));
            }
            Err(error) => {
                self.session.borrow_mut().live_agents = false;
                message(
                    hwnd,
                    &format!("Live agent access could not start: {error}"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }

    /// One request from an agent, on the window thread, as GTK's bridge.
    unsafe fn agent_request(
        &self,
        hwnd: HWND,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        use serde_json::{json, Value};
        let mode_name = |mode: Mode| match mode {
            Mode::Read => "read",
            Mode::Live => "live",
            Mode::Source => "source",
            Mode::Split => "split",
        };
        // Every open note: the active one reads from the editor.
        let active_source = self.source_text();
        let mut tabs = Vec::new();
        {
            let inactive = self.inactive.borrow();
            let document = self.document.borrow();
            let count = inactive.len() + 1;
            let mut rest = inactive.iter();
            for position in 0..count {
                let is_active = position == self.active.get();
                let doc = if is_active {
                    &*document
                } else {
                    rest.next().unwrap()
                };
                let source = if is_active {
                    active_source.clone()
                } else {
                    doc.text().to_owned()
                };
                let path = doc
                    .path()
                    .map(|path| {
                        let path = path.display().to_string();
                        path.strip_prefix(r"\\?\")
                            .map(str::to_owned)
                            .unwrap_or(path)
                    })
                    .unwrap_or_default();
                let id = if path.is_empty() {
                    format!("draft-{position}")
                } else {
                    format!("tab-{}", &crate::bridge::revision(&path)[..12])
                };
                tabs.push((id, position, is_active, label(doc), path, doc.dirty, source));
            }
        }
        let action = payload["action"].as_str().unwrap_or_default();
        if action == "list_tabs" {
            let list: Vec<Value> = tabs
                .iter()
                .map(|(id, _, active, title, path, dirty, source)| {
                    json!({
                        "id": id,
                        "windowId": "main",
                        "title": title,
                        "path": path,
                        "format": "markdown",
                        "isDirty": dirty,
                        "sourceLength": source.chars().count(),
                        "revision": crate::bridge::revision(source),
                        "active": active,
                    })
                })
                .collect();
            return Ok(json!({ "tabs": list }));
        }
        let tab_id = payload["tabId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 128)
            .ok_or("tabId is required")?;
        let (id, position, active, title, _, dirty, source) = tabs
            .into_iter()
            .find(|tab| tab.0 == tab_id)
            .ok_or("The requested live tab is no longer open")?;
        let current = crate::bridge::revision(&source);
        let base =
            json!({ "tabId": id, "revision": current, "sourceLength": source.chars().count() });
        let merge = |extra: Value| {
            let mut value = base.clone();
            if let (Value::Object(target), Value::Object(extra)) = (&mut value, extra) {
                target.extend(extra);
            }
            value
        };
        let check_revision = || -> Result<(), String> {
            (payload["expectedRevision"].as_str() == Some(current.as_str()))
                .then_some(())
                .ok_or_else(|| {
                    "Revision conflict: the note changed; read it again before editing".to_owned()
                })
        };
        let need_active = || -> Result<(), String> {
            active.then_some(()).ok_or_else(|| {
                "The note is not on screen; activate its tab and try again".to_owned()
            })
        };
        match action {
            "get_source" => Ok(merge(
                json!({ "source": source, "title": title, "isDirty": dirty }),
            )),
            "set_source" => {
                need_active()?;
                check_revision()?;
                let next = payload["source"].as_str().ok_or("source must be text")?;
                self.populating.set(true);
                self.set_editor_text(wide(next).as_ptr());
                self.populating.set(false);
                self.document.borrow_mut().dirty = true;
                self.refresh_tabs(hwnd);
                match self.mode.get() {
                    Mode::Live | Mode::Source => self.refresh_live(true),
                    Mode::Read => self.render(),
                    Mode::Split => {
                        self.render();
                        self.refresh_live(true);
                    }
                }
                Ok(json!({
                    "tabId": id,
                    "revision": crate::bridge::revision(next),
                    "sourceLength": next.chars().count(),
                    "isDirty": true,
                }))
            }
            "get_context" => {
                let limit = payload["limit"].as_u64().unwrap_or(6000).clamp(1, 12_000) as usize;
                let mode = self.mode.get();
                let (visible, selection) = if active && matches!(mode, Mode::Read | Mode::Split) {
                    read_surface::context(self.reader.get(), limit)
                } else {
                    let start = if active {
                        visible_character(self.source.get()).max(0) as usize
                    } else {
                        0
                    };
                    (source.chars().skip(start).take(limit).collect(), None)
                };
                Ok(merge(json!({
                    "title": title,
                    "mode": mode_name(if active { mode } else { Mode::Read }),
                    "active": active,
                    "isDirty": dirty,
                    "visibleText": visible,
                    "selection": selection,
                })))
            }
            "latex_review" => {
                let repairs = smd_document::repair::suggest_repairs(&source);
                let clip = |text: &str| text.chars().take(2000).collect::<String>();
                let view: Vec<Value> = repairs
                    .iter()
                    .take(40)
                    .enumerate()
                    .map(|(index, repair)| {
                        json!({
                            "index": index,
                            "before": clip(&repair.before),
                            "after": clip(&repair.after),
                            "reason": repair.reason,
                        })
                    })
                    .collect();
                let truncated = view.len() < repairs.len();
                Ok(merge(
                    json!({ "repairs": view, "total": repairs.len(), "truncated": truncated }),
                ))
            }
            "render_tab" => {
                need_active()?;
                let width = payload["width"].as_u64().unwrap_or(1600).clamp(64, 1600) as u32;
                let jpeg = match payload["imageFormat"].as_str().unwrap_or("png") {
                    "png" => false,
                    "jpeg" => true,
                    _ => return Err("imageFormat must be png or jpeg".into()),
                };
                let (data, w, h) = capture_view(hwnd, width, jpeg)?;
                Ok(merge(json!({
                    "title": title,
                    "mode": mode_name(self.mode.get()),
                    "mime_type": if jpeg { "image/jpeg" } else { "image/png" },
                    "data": base64_encode(&data),
                    "width": w,
                    "height": h,
                })))
            }
            "activate_document" | "open_document" => {
                if !active {
                    self.select(hwnd, position);
                }
                Ok(merge(json!({ "active": true })))
            }
            "save_document" => {
                need_active()?;
                check_revision()?;
                self.save(hwnd, false);
                Ok(merge(json!({ "saving": true })))
            }
            _ => Err("This operation is not available in the Windows edition yet".into()),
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
            PORTABLE => Format::Portable,
            THEMED_PDF => {
                let rgb = from_rgb(self.colors().accent);
                let [_, r, g, b] = rgb.to_be_bytes();
                let luminance =
                    0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
                let scale = (0.45 * 255.0 / luminance.max(1.0)).min(1.0);
                let [r, g, b] = [r, g, b].map(|byte| (scale * f64::from(byte)).round() as u8);
                Format::Pdf {
                    light_accent: Some(format!("#{r:02x}{g:02x}{b:02x}")),
                    options: None,
                }
            }
            _ => Format::Pdf { light_accent: None, options: None },
        };
        // Paper, margins and text first, as GTK's and Android's PDF sheet.
        let format = match format {
            Format::Pdf { light_accent, .. } => {
                let colors = self.colors();
                let saved = self.session.borrow().pdf_options.clone();
                let Some(options) = crate::pdf_options::ask(hwnd, saved.as_ref(), colors.canvas, colors.text, (colors.accent, colors.on_accent), colors.surface) else {
                    return;
                };
                self.session.borrow_mut().pdf_options = Some(options.clone());
                Format::Pdf { light_accent, options: Some(options.to_string()) }
            }
            other => other,
        };
        let suffix = format.extension();
        let filter = match suffix {
            "pdf" => "PDF document\0*.pdf\0\0",
            "reze" => "Reze note\0*.reze\0\0",
            _ => "Obsidian ZIP\0*.zip\0\0",
        };
        let suggested = path
            .file_stem()
            .map(|stem| format!("{}.{suffix}", stem.to_string_lossy()));
        let Some(output) =
            file_dialog_in(hwnd, true, filter, suffix, path.parent(), suggested.as_deref())
        else {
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
        if let Some(chosen) = crate::repair::choose(
            hwnd,
            &text,
            &changes,
            prompt::Style {
                background: colors.canvas,
                surface: colors.surface,
                text: colors.text,
                accent: colors.accent,
                on_accent: colors.on_accent,
                font: self.font.get(),
            },
        ) {
            if self.source_text() != text {
                message(
                    hwnd,
                    "The note changed. Open the review again to see current repairs.",
                    MB_OK,
                );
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
        use menu::Item;
        let items = if anchor == RECENT {
            let session = self.session.borrow();
            let mut items: Vec<_> = session
                .recent
                .iter()
                .enumerate()
                .map(|(index, path)| {
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    Item::new(RECENT_FIRST + index, name)
                })
                .collect();
            if items.is_empty() {
                items.push(Item::new(0, "No recent notes"));
            } else {
                items.push(Item::new(CLEAR_RECENT, "Clear recent notes"));
            }
            items
        } else if anchor == EXPORT_MENU {
            [
                (PDF, "Export PDF…"),
                (THEMED_PDF, "Export light Material PDF…"),
                (OBSIDIAN, "Export Obsidian ZIP…"),
                (PORTABLE, "Export Reze…"),
            ]
            .into_iter()
            .map(|(id, title)| Item::new(id, title))
            .collect::<Vec<_>>()
        } else if anchor == MORE {
            let folded = folded_tools(parent);
            let mut items: Vec<Item> = [(FIND, "Find in note"), (SHARE, "Share…"), (AGENTS, "AI agents…")]
                .into_iter()
                .filter(|(id, _)| folded.contains(id))
                .map(|(id, title)| Item::new(id, title))
                .collect();
            let first = items.len();
            items.extend([
                (RECENT, "Recent notes"),
                (SAVE_AS, "Save as…"),
                (WORDS, "Word count"),
                (PRESENT_STEPS, "Present steps…"),
                (VIEW_MEDIA, "View media…"),
                (REPAIR, "Repair LaTeX…"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (id, title))| {
                let item = Item::new(id, title);
                if index == 0 && first > 0 { item.group() } else { item }
            }));
            items
        } else {
            let dark = self.session.borrow().theme == Some(Theme::Dark);
            let mut items = [
                (LIGHT, "Light"),
                (DARK, "Dark"),
                (SEED, "Custom seed colour…"),
                (RESET_SEED, "Reset seed colour"),
                (SAVE_AS, "Save as…"),
                (WORDS, "Word count"),
                (PRESENT_STEPS, "Present steps…"),
                (AGENTS, "AI agents…"),
                (REPAIR, "Repair LaTeX…"),
            ]
            .into_iter()
            .map(|(id, title)| Item::new(id, title))
            .collect::<Vec<_>>();
            items[usize::from(dark)].checked = true;
            items
        };
        let mut rect = RECT::default();
        GetWindowRect(
            GetDlgItem(parent, if anchor == RECENT || folded_tools(parent).contains(&anchor) { MORE } else { anchor } as i32),
            &mut rect,
        );
        if self.fullscreen.get().is_some() && anchor == EXPORT_MENU {
            let study = self.study.get();
            if let Some(&(_, button)) = self
                .study_buttons(study)
                .iter()
                .find(|&&(id, _)| id == EXPORT_MENU)
            {
                rect = button;
                MapWindowPoints(study, null_mut(), (&mut rect as *mut RECT).cast(), 2);
            }
        }
        let colors = self.colors();
        menu::show(
            parent,
            rect,
            &items,
            menu::Style {
                background: colors.surface,
                selected: colors.tabs,
                ink: colors.text,
                font: self.font.get(),
            },
        )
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
        if !self.load_editor() {
            return;
        }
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

    /// Keep an image with the note and return its Markdown target: inside a
    /// portable note, beside a saved one, or, for a note not saved yet, in
    /// the new-note folder (where Save starts), moving with it on first save.
    unsafe fn store_image(&self, bytes: &[u8], name_hint: &str) -> Option<String> {
        let parent = GetParent(self.source.get());
        let mut borrowed = self.document.borrow_mut();
        let document = &mut *borrowed;
        let result = match document.file.as_mut() {
            Some(note) => note.insert_asset(bytes, name_hint),
            None => match crate::session::new_note_folder() {
                // Its first save finds the picture again from its link.
                Some(folder) => storage::insert_untitled_asset(&folder, bytes, name_hint),
                None => Err(anyhow::anyhow!("Choose a new note location in Settings › Writing first.")),
            },
        };
        drop(borrowed);
        match result {
            Ok(target) => Some(target),
            Err(error) => {
                message(parent, &format!("{error:#}"), MB_OK | MB_ICONERROR);
                None
            }
        }
    }

    /// Images go in at the caret, one per paragraph, replacing a selection.
    unsafe fn insert_images(&self, targets: &[String]) {
        if targets.is_empty() {
            return;
        }
        let text = self.source_text();
        let (start, end) = self.selection(&text);
        let replacement = targets.iter().map(|target| format!("![Image]({target})")).collect::<Vec<_>>().join("\n\n");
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

    unsafe fn insert_image(&self, bytes: &[u8], name_hint: &str) {
        if let Some(target) = self.store_image(bytes, name_hint) {
            self.insert_images(&[target]);
        }
    }

    /// Image files (dropped or copied in File Explorer), as GTK takes them:
    /// up to 24 at once, each up to 25 MB; other files are skipped.
    unsafe fn insert_image_files(&self, paths: &[PathBuf]) -> bool {
        let mut targets = Vec::new();
        let mut skipped = Vec::new();
        for path in paths.iter().take(MAX_DROPPED_IMAGES) {
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            match read_image_file(path) {
                Ok(bytes) => {
                    if let Some(target) = self.store_image(&bytes, &name) {
                        targets.push(target);
                    }
                }
                Err(_) => skipped.push(name),
            }
        }
        if paths.len() > MAX_DROPPED_IMAGES {
            skipped.push(format!("{} more", paths.len() - MAX_DROPPED_IMAGES));
        }
        self.insert_images(&targets);
        if !skipped.is_empty() && targets.is_empty() {
            message(
                GetParent(self.source.get()),
                &format!("Could not read image. {}", skipped.join(", ")),
                MB_OK | MB_ICONERROR,
            );
        }
        !targets.is_empty()
    }

    unsafe fn drop_image(&self, drop: HDROP) {
        let mut point = POINT::default();
        let client = DragQueryPoint(drop, &mut point) != 0;
        let paths = clipboard::drop_paths(drop);
        DragFinish(drop);
        if paths.is_empty() {
            return;
        }
        if client {
            let editor = self.source.get();
            let offset = SendMessageW(editor, EM_CHARFROMPOS, 0, (&point as *const POINT) as isize);
            if offset >= 0 {
                SendMessageW(editor, EM_SETSEL, offset as usize, offset);
            }
        }
        self.insert_image_files(&paths);
    }

    unsafe fn paste_image(&self) -> bool {
        let Some(contents) = clipboard::read(self.source.get()) else {
            return false;
        };
        if !contents.files.is_empty() && contents.files.iter().all(|path| smd_portable::asset_mime(&path.to_string_lossy()).is_some()) {
            return self.insert_image_files(&contents.files);
        }
        let Some(bytes) = contents.image.filter(|_| contents.text.is_none()) else {
            return false;
        };
        self.insert_image(&bytes, "image.png");
        true
    }

    unsafe fn paste(&self) -> bool {
        let Some(contents) = clipboard::read(self.source.get()) else {
            return false;
        };
        // Files copied in File Explorer: images go in as pictures.
        if !contents.files.is_empty() && contents.files.iter().all(|path| smd_portable::asset_mime(&path.to_string_lossy()).is_some()) {
            return self.insert_image_files(&contents.files);
        }
        if let Some(bytes) = contents.image.as_deref() {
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
            .and_then(|plain| {
                editing::paste_text(
                    plain,
                    &selected,
                    &before,
                    self.session.borrow().preferences.youtube_cards,
                )
            })
            .or_else(|| {
                (!editing::in_code(&before))
                    .then_some(contents.html)
                    .flatten()
                    .map(|html| editing::html_to_markdown(&html))
                    .filter(|text| !text.is_empty())
            })
            .map(|text| {
                if self.session.borrow().preferences.latex_autofix && !editing::in_code(&before) {
                    smd_document::repair::repair_pasted(&text, &before)
                } else {
                    text
                }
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
        let tree = unsafe { sidebar::notes(self.tree.get()) };
        let mut paths: Vec<_> = nearby
            .chain(tree)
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
        if event.hwnd != self.source.get() {
            return false;
        }
        if self.mode.get() == Mode::Source {
            if event.message == WM_KEYDOWN
                && event.wParam == 86
                && GetKeyState(VK_CONTROL as i32) < 0
            {
                // Text goes in as it is; an image still becomes a picture.
                if !self.paste_image() {
                    SendMessageW(event.hwnd, EM_PASTESPECIAL, CF_UNICODETEXT as usize, 0);
                }
                return true;
            }
            return false;
        }
        let action = match (event.message, event.wParam) {
            (WM_KEYDOWN, 13 | 32 | 66 | 73 | 75 | 86) if GetKeyState(VK_CONTROL as i32) < 0 => {
                event.wParam
            }
            (WM_KEYDOWN, 8)
                if GetKeyState(VK_CONTROL as i32) >= 0
                    && GetKeyState(VK_MENU as i32) >= 0
                    && self.session.borrow().preferences.auto_pair =>
            {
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
            (WM_KEYDOWN, 8) => editor::backspace_edit(&text, start, end),
            (WM_CHAR, key) if self.session.borrow().preferences.auto_pair => {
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
        if source.is_null() {
            return;
        }
        let anchor = visible_character(source);
        let format = CharFormat::source(
            self.colors().text,
            mode,
            self.session
                .borrow()
                .reading
                .sized(read_surface::logical_height(self.reader.get()))
                .normalized()
                .size,
        );
        let populating = self.populating.replace(true);
        // A mode's look is not an edit: Ctrl+Z must never undo it.
        let document = self.text_document();
        if let Some(document) = &document {
            let _ = document.Undo(windows::Win32::UI::Controls::RichEdit::tomSuspend.0);
        }
        SendMessageW(
            source,
            EM_SETCHARFORMAT,
            SCF_ALL,
            (&format as *const CharFormat) as isize,
        );
        if let Some(document) = &document {
            let _ = document.Undo(windows::Win32::UI::Controls::RichEdit::tomResume.0);
        }
        self.populating.set(populating);
        restore_character(source, anchor);
    }

    /// What Live's styling depends on: the text, the colours and the text size.
    unsafe fn live_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.source_text().hash(&mut hasher);
        let colors = self.colors();
        (colors.text, colors.accent, colors.surface).hash(&mut hasher);
        self.session
            .borrow()
            .reading
            .sized(read_surface::logical_height(self.reader.get()))
            .normalized()
            .size
            .hash(&mut hasher);
        hasher.finish()
    }

    unsafe fn refresh_live(&self, reparse: bool) {
        if !matches!(self.mode.get(), Mode::Live | Mode::Source | Mode::Split) || self.populating.get() || !self.source_loaded.get() {
            return;
        }
        let source = self.source.get();
        let mut caret = 0u32;
        SendMessageW(source, EM_GETSEL, (&mut caret as *mut u32) as usize, 0);
        let top = visible_character(source).max(0) as i32;
        self.populating.set(true);
        // A rendered block the caret enters (or leaves) needs a new pass.
        let mut reinstall = reparse;
        if !reinstall {
            let scrolled = self.live.borrow().as_ref().is_none_or(|projection| projection.viewport_changed(top));
            reinstall = scrolled;
        }
        if !reinstall {
            let entered = self.live.borrow_mut().as_mut().is_some_and(|projection| projection.follow(source, caret as i32));
            reinstall = entered;
        }
        if reinstall {
            let text = self.source_text();
            // The new pass restyles what changed and returns what the last
            // one styled outside its band to plain, in one batch.
            let previous = self.live.take();
            let colors = self.colors();
            let palette = self.media_palette();
            let origin = self.media_origin();
            self.live_art
                .borrow_mut()
                .prepare(colors.text, &palette, origin.as_ref().map(|origin| origin.path.clone()));
            let art = self.live_art.borrow();
            let embeds = self.live_embeds.borrow();
            let projection = live::Projection::install(
                source,
                &text,
                caret as i32,
                top,
                live::Ink {
                    text: colors.text,
                    accent: colors.accent,
                    canvas: colors.canvas,
                    outline: colors.outline,
                },
                self.session
                    .borrow()
                    .reading
                    .sized(read_surface::logical_height(self.reader.get()))
                    .normalized()
                    .size,
                (self.mode.get() != Mode::Live).then(|| {
                    // Markdown marks in Source and Split (as GTK): the text's ink, part way to the page.
                    let (ink, page) = (colors.text, colors.surface);
                    let mix = |shift: u32| {
                        let a = (ink >> shift) & 255;
                        let b = (page >> shift) & 255;
                        ((a * 55 + b * 45) / 100) << shift
                    };
                    mix(0) | mix(8) | mix(16)
                }),
                &|markdown| embeds.height(markdown),
                &|wanted| art.picture(wanted),
                previous.as_ref(),
            );
            if projection.is_none() {
                if let Some(previous) = previous.as_ref() {
                    previous.clear(source, colors.text);
                }
            }
            drop(embeds);
            drop(art);
            if let Some(projection) = projection.as_ref() {
                let missing = projection.missing();
                if !missing.is_empty() {
                    self.live_art
                        .borrow_mut()
                        .request(missing, GetParent(source), origin, palette);
                }
            }
            self.live.replace(projection);
            self.sync_embeds();
        }
        self.populating.set(false);
        if reinstall {
            // Placing the blocks can paint the editor at once, while Live's
            // own marks (bullets, rules, inline pictures) are not drawn;
            // paint it again now that they can be.
            InvalidateRect(source, null(), 0);
        }
    }

    /// Lay Live's rendered blocks (Read surfaces) over the room the editor
    /// keeps for them; none outside Live.
    unsafe fn sync_embeds(&self) {
        let source = self.source.get();
        let live = self.live.borrow();
        let blocks: Vec<&live::Shown> = match live.as_ref() {
            Some(projection) if self.mode.get() == Mode::Live => projection.rendered().collect(),
            _ => Vec::new(),
        };
        let session = self.session.borrow();
        let (reading, reduce_motion) = (session.reading, session.preferences.reduce_motion);
        drop(session);
        let placing = self.placing.replace(true);
        let mut embeds = self.live_embeds.borrow_mut();
        embeds.sync(source, &blocks, self.reader_colors(), reading, reduce_motion, &|markdown, positions| {
            self.embed_preview(markdown, positions)
        });
        embeds.place(source, &blocks);
        self.placing.set(placing);
    }

    fn embed_preview(&self, markdown: &str, positions: &crate::projection::StepPositions) -> reader::Preview {
        reader::Preview {
            source: reader::Source::Edited(markdown.to_owned()),
            text: self.colors().text,
            origin: self.media_origin(),
            palette: self.media_palette(),
            step_positions: positions.clone(),
            cells: Arc::new(HashMap::new()),
        }
    }

    /// Follow the editor's scrolling and edits with the rendered blocks.
    unsafe fn place_embeds(&self) {
        if self.placing.get() || self.populating.get() || self.mode.get() != Mode::Live {
            return;
        }
        let (Ok(live), Ok(mut embeds)) = (self.live.try_borrow(), self.live_embeds.try_borrow_mut()) else {
            return;
        };
        let Some(projection) = live.as_ref() else { return };
        if embeds.is_empty() {
            return;
        }
        self.placing.set(true);
        let blocks: Vec<&live::Shown> = projection.rendered().collect();
        embeds.place(self.source.get(), &blocks);
        self.placing.set(false);
    }

    unsafe fn clear_embeds(&self) {
        self.live_embeds.borrow_mut().clear();
    }

    /// Read laid out a rendered block: give its line that height.
    unsafe fn embed_height(&self, hwnd: HWND, height: i32) {
        if height <= 0 {
            return;
        }
        self.live_embeds.borrow_mut().reported(hwnd, height);
        let Some((first, ..)) = self.live_embeds.borrow().get(hwnd).and_then(|embed| embed.block) else {
            return;
        };
        let source = self.source.get();
        let populating = self.populating.replace(true);
        if let Some(block) = self.live.borrow_mut().as_mut().and_then(|projection| projection.shown_mut(first)) {
            if block.height != height && !block.revealed {
                block.height = height;
                live::reserve(source, block);
            }
        }
        self.populating.set(populating);
        self.place_embeds();
    }

    /// A click on a rendered block brings its Markdown back, caret first.
    unsafe fn embed_click(&self, hwnd: HWND) {
        let Some((first, ..)) = self.live_embeds.borrow().get(hwnd).and_then(|embed| embed.block) else {
            return;
        };
        let source = self.source.get();
        SetFocus(source);
        SendMessageW(source, EM_SETSEL, first as usize, first as isize);
        self.refresh_live(false);
        SendMessageW(source, EM_SCROLLCARET, 0, 0);
    }

    /// A step deck's buttons inside a rendered block.
    unsafe fn embed_step(&self, parent: HWND, hwnd: HWND, packed: isize) {
        let (local, action) = ((packed / 4) as usize, packed % 4 - 1);
        let Some((markdown, note_byte, dedent)) = self
            .live_embeds
            .borrow()
            .get(hwnd)
            .and_then(|embed| embed.block.map(|(_, byte, dedent)| (embed.markdown.clone(), byte, dedent)))
        else {
            return;
        };
        if action == 0 {
            if dedent == 0 {
                self.step_action(parent, note_byte + local, 0);
            }
            return;
        }
        let Some(deck) = crate::projection::deck_at(&markdown, local) else {
            return;
        };
        let mut embeds = self.live_embeds.borrow_mut();
        let Some(embed) = embeds.get_mut(hwnd) else { return };
        let current = embed.positions.get(&local).copied().unwrap_or(0);
        let next = (current as isize + action).clamp(0, deck.steps.len() as isize - 1) as usize;
        embed.positions.insert(local, next);
        if dedent == 0 {
            self.document.borrow_mut().step_positions.insert(note_byte + local, next);
        }
        embeds.refresh(hwnd, &|markdown, positions| self.embed_preview(markdown, positions));
    }

    /// A picture or diagram inside a rendered block, opened full screen.
    unsafe fn embed_media(&self, parent: HWND, hwnd: HWND, index: usize) {
        let deck = self
            .live_embeds
            .borrow()
            .get(hwnd)
            .and_then(|embed| crate::projection::media_deck(&embed.markdown, &embed.positions));
        if let Some(deck) = deck {
            let colors = self.colors();
            presenter::open_at(
                parent,
                deck,
                self.media_origin(),
                self.media_palette(),
                [colors.canvas, colors.text, colors.accent],
                index,
                true,
            );
        }
    }

    /// Live's clicks on the editor: a task box ticks, Ctrl+click follows a
    /// link. True when the click was taken.
    unsafe fn live_click(&self, edit: HWND, x: i32, y: i32, control: bool) -> bool {
        if self.mode.get() != Mode::Live {
            return false;
        }
        let character = live::character_at(edit, x, y);
        if character < 0 {
            return false;
        }
        if control {
            let text = self.source_text();
            let chars = crate::live_blocks::characters_before(&text, character as usize) as i32;
            let Some(target) = smd_document::link_at(&text, chars) else {
                return false;
            };
            if let Some(fragment) = target.strip_prefix('#') {
                if let Some(byte) = crate::live_blocks::heading_for(&text, fragment) {
                    let at = text[..byte].encode_utf16().count();
                    SendMessageW(edit, EM_SETSEL, at, at as isize);
                    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
                }
            } else {
                if let Ok(mut slot) = read_surface::CLICKED_LINK.lock() {
                    *slot = Some(target);
                }
                PostMessageW(GetParent(edit), read_surface::READER_LINK, 0, 0);
            }
            return true;
        }
        let found = self.live.borrow().as_ref().and_then(|projection| projection.box_at(character));
        let Some((range, checked)) = found else {
            return false;
        };
        // Only a click on the drawn box itself, not the text after it.
        let start = live::position(edit, range.start);
        let end = live::position(edit, range.end);
        if end.y == start.y && (x < start.x || x > end.x) {
            return false;
        }
        let (mut from, mut to) = (0u32, 0u32);
        SendMessageW(edit, EM_GETSEL, (&mut from as *mut u32) as usize, (&mut to as *mut u32) as isize);
        let mark = wide(crate::live_blocks::toggled(checked));
        SendMessageW(edit, EM_SETSEL, (range.start + 1) as usize, (range.start + 2) as isize);
        SendMessageW(edit, EM_REPLACESEL, 1, mark.as_ptr() as isize);
        SendMessageW(edit, EM_SETSEL, from as usize, to as isize);
        true
    }

    unsafe fn show_mode(&self, parent: HWND, mode: Mode) {
        let mode = if mode != Mode::Read && !self.load_editor() {
            Mode::Read
        } else {
            mode
        };
        let previous = self.mode.replace(mode);
        if previous != mode && !self.session.borrow().preferences.reduce_motion {
            self.mode_pop.set(Some(std::time::Instant::now()));
            SetTimer(parent, MODE_TIMER, 8, None);
        }
        // Live → Read keeps Live's styling in the hidden editor, so going back
        // to Live with the same text and look needs no new pass (as GTK).
        let parked = self.live_parked.take();
        let park = previous == Mode::Live && mode == Mode::Read && self.live.borrow().is_some();
        let resume = mode == Mode::Live && parked.is_some() && parked == Some(self.live_key());
        if park {
            self.live_parked.set(Some(self.live_key()));
        } else if parked.is_some() && !resume {
            // Leaving the parked Live for another mode, or the note changed:
            // finish leaving Live now.
            let populating = self.populating.replace(true);
            if let Some(projection) = self.live.take() {
                projection.clear(self.source.get(), self.colors().text);
            }
            self.clear_embeds();
            self.populating.set(populating);
            self.style_editor(mode);
        }
        // Live and Source both colour the editor; switching between them
        // restyles from scratch.
        if matches!(previous, Mode::Live | Mode::Source | Mode::Split) && mode != previous && !park {
            let populating = self.populating.replace(true);
            if let Some(projection) = self.live.take() {
                projection.clear(self.source.get(), self.colors().text);
            }
            self.clear_embeds();
            self.populating.set(populating);
            KillTimer(parent, LIVE_TIMER);
            KillTimer(parent, LIVE_SCROLL_TIMER);
        }
        if !park && parked.is_none() && (previous == Mode::Live) != (mode == Mode::Live) {
            self.style_editor(mode);
        }
        if matches!(mode, Mode::Read | Mode::Split) {
            self.render();
        }
        self.highlight_reader();
        self.layout(parent);
        if resume {
            self.refresh_live(false);
        } else if matches!(mode, Mode::Live | Mode::Source | Mode::Split) {
            self.live_needs_parse.set(true);
            SetTimer(parent, LIVE_TIMER, 75, None);
        }
        for &button in self.buttons.borrow().iter() {
            InvalidateRect(button, null(), 1);
        }
        SetFocus(if mode == Mode::Read {
            self.reader.get()
        } else {
            self.source.get()
        });
    }

    /// Where the note's pictures resolve: beside it (or inside it), or for
    /// an Untitled note in the new-note folder, where its pasted or dropped
    /// pictures wait for its first save.
    fn media_origin(&self) -> Option<media::Source> {
        match self.document.borrow().file.as_ref() {
            Some(file) => Some(media::Source {
                path: file.path.clone(),
                note: file.note.clone(),
            }),
            None => crate::session::new_note_folder().and_then(|folder| media::holding_source(&folder)),
        }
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

    fn reader_colors(&self) -> read_surface::Colors {
        let colors = self.colors();
        read_surface::Colors {
            background: colors.canvas,
            text: colors.text,
            surface: colors.surface,
            accent: colors.accent,
            outline: colors.outline,
            muted: colors.muted,
            on_accent: colors.on_accent,
            callout_surface: colors.canvas,
            backdrop: colors.backdrop,
        }
    }

    /// Run a Python cell, or stop it when it is already running.
    unsafe fn run_cell(&self, hwnd: HWND, index: usize) {
        let Some(code) = read_surface::cell_code(self.reader.get(), index) else {
            return;
        };
        let key = crate::python::cell_key(&code);
        if let Some(stop) = self.cell_runs.borrow().get(&key) {
            stop.store(true, Ordering::Relaxed);
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.cell_runs.borrow_mut().insert(key, stop.clone());
        self.cells.borrow_mut().insert(
            key,
            crate::python::CellView {
                text: "Running… (click Run again to stop)".into(),
                figures: Vec::new(),
            },
        );
        self.render();
        let folder = self
            .document
            .borrow()
            .path()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        let window = hwnd as usize;
        std::thread::spawn(move || {
            let result = match crate::python::chosen() {
                Some(python) => crate::python::run_cell(&python, &code, folder.as_deref(), &stop),
                None => Err("Python isn't set up yet. Set it up in Settings › Python.".into()),
            };
            let done = Box::into_raw(Box::new((key, crate::python::view(result))));
            if PostMessageW(window as HWND, CELL_DONE, 0, done as isize) == 0 {
                drop(Box::from_raw(done));
            }
        });
    }

    unsafe fn render(&self) {
        let document = self.document.borrow();
        let note = document.path().map(Path::to_path_buf);
        if *self.cells_note.borrow() != note {
            self.cells.borrow_mut().clear();
            self.cells_note.replace(note);
        }
        let source = if document.dirty {
            reader::Source::Edited(self.source_text())
        } else if let Some(file) = &document.file {
            reader::Source::Note(file.note.clone())
        } else {
            reader::Source::Edited(document.text().to_owned())
        };
        read_surface::request(
            self.reader.get(),
            reader::Preview {
                source,
                text: self.colors().text,
                origin: self.media_origin(),
                palette: self.media_palette(),
                step_positions: document.step_positions.clone(),
                cells: Arc::new(self.cells.borrow().clone()),
            },
            document.reader_anchor,
        );
    }

    unsafe fn highlight_reader(&self) {
        let position = if self.mode.get() == Mode::Split
            && !self.populating.get()
            && self.session.borrow().preferences.split_sync
        {
            let mut start = 0u32;
            SendMessageW(
                self.source.get(),
                EM_GETSEL,
                (&mut start as *mut u32) as usize,
                0,
            );
            Some(start as usize)
        } else {
            None
        };
        read_surface::highlight(self.reader.get(), position);
    }

    fn split_syncs(&self) -> bool {
        self.mode.get() == Mode::Split && !self.populating.get() && self.session.borrow().preferences.split_sync
    }

    /// Split: line the other pane up with the leading one, as GTK's.
    unsafe fn split_follow(&self, from_reader: bool) {
        if !self.split_syncs() || self.split_busy.get() {
            return;
        }
        let (source, reader) = (self.source.get(), self.reader.get());
        let Some((scroll, reader_max, top_block, anchors)) = read_surface::split_view(reader) else {
            return;
        };
        if anchors.is_empty() {
            return;
        }
        let mut client = RECT::default();
        GetClientRect(source, &mut client);
        // The source's scroll position in pixels, and whether its last line shows.
        let mut at = POINT::default();
        SendMessageW(source, EM_GETSCROLLPOS_SYNC, 0, (&mut at as *mut POINT) as isize);
        let bottom_char = live::character_at(source, client.left + 1, client.bottom - 1);
        let last_shown = SendMessageW(source, EM_EXLINEFROMCHAR, 0, bottom_char as isize)
            >= SendMessageW(source, EM_GETLINECOUNT, 0, 0) - 1;
        let source_y = |offset: usize| f64::from(live::position(source, offset as i32).y);
        let reader_y = |block: usize| read_surface::block_top(reader, block).map_or(0.0, f64::from);
        self.split_busy.set(true);
        if from_reader {
            let (before, after) = crate::split_sync::around(&anchors, top_block, true);
            // (reader y, the source's y from its client top)
            let points: Vec<(f64, f64)> =
                [before, after].into_iter().flatten().map(|index| (reader_y(anchors[index].1), source_y(anchors[index].0))).collect();
            let top = f64::from(scroll);
            if top <= 0.5 {
                SendMessageW(source, WM_VSCROLL, SB_TOP as usize, 0);
            } else if top >= f64::from(reader_max) - 0.5 {
                SendMessageW(source, WM_VSCROLL, SB_BOTTOM as usize, 0);
            } else if !points.is_empty() {
                let shift = smd_document::editing::interpolate(&points, top).round() as i32;
                if shift != 0 {
                    let mut to = POINT { x: at.x, y: (at.y + shift).max(0) };
                    SendMessageW(source, EM_SETSCROLLPOS_BAR, 0, (&mut to as *mut POINT) as isize);
                }
            }
            let mut now = POINT::default();
            SendMessageW(source, EM_GETSCROLLPOS_SYNC, 0, (&mut now as *mut POINT) as isize);
            self.split_source_y.set(now.y);
            InvalidateRect(source, null(), 0);
        } else {
            let top_char = live::character_at(source, client.left + 1, client.top).max(0) as usize;
            let (before, after) = crate::split_sync::around(&anchors, top_char, false);
            // (the source's y from its client top, reader y)
            let points: Vec<(f64, f64)> =
                [before, after].into_iter().flatten().map(|index| (source_y(anchors[index].0), reader_y(anchors[index].1))).collect();
            let at_start = at.y <= 0;
            let at_end = !at_start && last_shown;
            let y = crate::split_sync::target(&points, 0.0, at_start, at_end, f64::from(reader_max));
            read_surface::scroll_to(reader, y as f32);
            self.split_source_y.set(at.y);
        }
        self.split_busy.set(false);
    }

    /// Split: a click in the reader puts the source caret at that block.
    unsafe fn split_click(&self, block: usize) {
        if self.mode.get() != Mode::Split {
            return;
        }
        let source = self.source.get();
        let Some((.., anchors)) = read_surface::split_view(self.reader.get()) else { return };
        let Some(offset) = crate::split_sync::source_of(&anchors, block) else { return };
        // Keep the panes where they are: the caret lands on screen already
        // when they are in step, else the source scrolls to it.
        self.split_reader_leads.set(true);
        SendMessageW(source, EM_SETSEL, offset, offset as isize);
        SendMessageW(source, EM_SCROLLCARET, 0, 0);
        SetFocus(source);
        self.highlight_reader();
    }

    unsafe fn toggle_fullscreen(&self, hwnd: HWND) {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if let Some(placement) = self.fullscreen.take() {
            SetWindowLongW(hwnd, GWL_STYLE, (style | WS_OVERLAPPEDWINDOW) as i32);
            SetWindowPlacement(hwnd, &placement);
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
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
                || GetMonitorInfoW(
                    MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                ) == 0
            {
                return;
            }
            self.fullscreen.set(Some(placement));
            SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW) as i32);
            let rect = monitor.rcMonitor;
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.apply_theme(hwnd);
        self.show_mode(hwnd, self.mode.get());
        if self.fullscreen.get().is_some() {
            // Show the way out for a moment, then get out of the way.
            self.show_study(hwnd, true);
            SetTimer(hwnd, STUDY_TIMER, 2200, None);
        } else {
            KillTimer(hwnd, STUDY_TIMER);
            KillTimer(hwnd, STUDY_SLIDE_TIMER);
            self.study_slide.set(None);
            self.study_shown.set(false);
            ShowWindow(self.study.get(), SW_HIDE);
        }
    }

    unsafe fn hover(&self, hwnd: HWND, id: usize) {
        let previous = self.hovered.replace(id);
        if previous != id {
            for button in [previous, id] {
                if button != 0 {
                    InvalidateRect(GetDlgItem(hwnd, button as i32), null(), 0);
                }
            }
        }
    }

    unsafe fn over_study(&self) -> bool {
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        let mut rect = RECT::default();
        GetWindowRect(self.study.get(), &mut rect);
        rect.bottom += self.scale(self.study.get(), 24);
        IsWindowVisible(self.study.get()) != 0 && PtInRect(&rect, point) != 0
    }

    /// In fullscreen the pointer at the top edge brings the study bar; it
    /// leaves 2.2 s after the pointer does, as GTK's.
    unsafe fn study_pointer(&self, hwnd: HWND) {
        if self.fullscreen.get().is_none() {
            return;
        }
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        ScreenToClient(hwnd, &mut point);
        if !self.study_shown.get() {
            if point.y <= self.scale(hwnd, 3) {
                KillTimer(hwnd, STUDY_TIMER);
                self.show_study(hwnd, true);
            }
        } else if self.over_study() {
            KillTimer(hwnd, STUDY_TIMER);
        } else {
            SetTimer(hwnd, STUDY_TIMER, 2200, None);
        }
    }

    unsafe fn show_study(&self, hwnd: HWND, show: bool) {
        if self.study_shown.get() == show && self.study_slide.get().is_none() {
            return;
        }
        self.study_shown.set(show);
        let study = self.study.get();
        if show {
            InvalidateRect(study, null(), 0);
        }
        if self.session.borrow().preferences.reduce_motion {
            self.study_slide.set(None);
            let mut client = RECT::default();
            GetClientRect(hwnd, &mut client);
            SetWindowPos(
                study,
                HWND_TOP,
                0,
                0,
                client.right,
                self.scale(hwnd, 56),
                SWP_NOACTIVATE | if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW },
            );
            return;
        }
        self.study_slide
            .set(Some((std::time::Instant::now(), show)));
        SetTimer(hwnd, STUDY_SLIDE_TIMER, 8, None);
        self.slide_study(hwnd);
    }

    /// How far the mode pill has grown, 0..1 (past 1 briefly with
    /// expressive motion), or 1 when still.
    fn mode_scale(&self) -> f32 {
        let Some(start) = self.mode_pop.get() else { return 1.0 };
        let t = (start.elapsed().as_secs_f32() / MODE_SECONDS).min(1.0);
        if self.session.borrow().preferences.expressive_motion {
            // Back-ease: overshoots a little and settles, like GTK's spring.
            let (c1, u) = (1.7_f32, t - 1.0);
            1.0 + (c1 + 1.0) * u.powi(3) + c1 * u.powi(2)
        } else {
            1.0 - (1.0 - t).powi(3)
        }
    }

    unsafe fn slide_sidebar(&self, hwnd: HWND) {
        if self.sidebar_open.get() && !self.session.borrow().preferences.reduce_motion {
            self.sidebar_slide.set(Some(std::time::Instant::now()));
            SetTimer(hwnd, SIDEBAR_TIMER, 8, None);
        }
    }

    /// Only the tree moves while it slides; the note settles at once.
    unsafe fn sidebar_frame(&self, hwnd: HWND) {
        let Some(start) = self.sidebar_slide.get() else {
            KillTimer(hwnd, SIDEBAR_TIMER);
            return;
        };
        let done = start.elapsed().as_secs_f32() >= SIDEBAR_SECONDS;
        if done {
            KillTimer(hwnd, SIDEBAR_TIMER);
            self.sidebar_slide.set(None);
        }
        let mut rect = RECT::default();
        GetWindowRect(self.tree.get(), &mut rect);
        let mut origin = POINT { x: rect.left, y: rect.top };
        ScreenToClient(hwnd, &mut origin);
        let sidebar = self.scale(hwnd, 213);
        let margin = self.scale(hwnd, 12);
        let t = (start.elapsed().as_secs_f32() / SIDEBAR_SECONDS).min(1.0);
        let eased = if self.session.borrow().preferences.expressive_motion {
            let (c1, u) = (1.2_f32, t - 1.0);
            1.0 + (c1 + 1.0) * u.powi(3) + c1 * u.powi(2)
        } else {
            1.0 - (1.0 - t).powi(3)
        };
        let x = margin + if done { 0 } else { ((eased - 1.0) * sidebar as f32).round() as i32 };
        SetWindowPos(self.tree.get(), null_mut(), x, origin.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }

    unsafe fn pop_mode(&self, hwnd: HWND) {
        let done = self
            .mode_pop
            .get()
            .is_none_or(|start| start.elapsed().as_secs_f32() >= MODE_SECONDS);
        if done {
            KillTimer(hwnd, MODE_TIMER);
            self.mode_pop.set(None);
        }
        for (&(id, _), &button) in TOOLBAR.iter().zip(self.buttons.borrow().iter()) {
            if matches!(id, LIVE | SOURCE | READ | SPLIT) {
                InvalidateRect(button, null(), 0);
            }
        }
    }

    unsafe fn slide_study(&self, hwnd: HWND) {
        let Some((start, show)) = self.study_slide.get() else {
            KillTimer(hwnd, STUDY_SLIDE_TIMER);
            return;
        };
        let t = (start.elapsed().as_secs_f32() / 0.22).min(1.0);
        let springy = {
            let prefs = self.session.borrow().preferences;
            prefs.expressive_motion && !prefs.reduce_motion
        };
        let eased = if springy && show {
            // Expressive motion: a small overshoot that settles, as GTK's springs.
            let (c1, u) = (1.4_f32, t - 1.0);
            1.0 + (c1 + 1.0) * u.powi(3) + c1 * u.powi(2)
        } else {
            1.0 - (1.0 - t).powi(3)
        };
        let progress = if show { eased } else { 1.0 - eased };
        let height = self.scale(hwnd, 56);
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client);
        let y = ((progress - 1.0) * height as f32).round() as i32;
        SetWindowPos(
            self.study.get(),
            HWND_TOP,
            0,
            y,
            client.right,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if t >= 1.0 {
            KillTimer(hwnd, STUDY_SLIDE_TIMER);
            self.study_slide.set(None);
            if !show {
                ShowWindow(self.study.get(), SW_HIDE);
            }
        }
    }

    unsafe fn study_buttons(&self, study: HWND) -> Vec<(usize, RECT)> {
        let mut client = RECT::default();
        GetClientRect(study, &mut client);
        let size = self.scale(study, 40);
        let top = (client.bottom - size) / 2;
        let mut right = client.right - self.scale(study, 12);
        STUDY_BUTTONS
            .iter()
            .map(|&(id, _)| {
                let rect = RECT {
                    left: right - size,
                    top,
                    right,
                    bottom: top + size,
                };
                right -= size + self.scale(study, 6);
                (id, rect)
            })
            .collect()
    }

    unsafe fn change_zoom(&self, command: usize) {
        let current = self.zoom.get() as f64;
        let next = match command {
            ZOOM_IN => (current * 1.1).round() as usize,
            ZOOM_OUT => (current / 1.1).round() as usize,
            _ => 100,
        };
        self.set_zoom(next);
    }

    unsafe fn set_zoom(&self, next: usize) {
        let next = next.clamp(40, 300);
        if self.zoom.replace(next) != next {
            self.session.borrow_mut().zoom = Some(next);
            self.apply_zoom();
            let parent = GetParent(self.reader.get());
            for id in [ZOOM_RESET, ZOOM_SLIDER] {
                InvalidateRect(GetDlgItem(parent, id as i32), null(), 0);
            }
        }
    }

    unsafe fn apply_zoom(&self) {
        let source = self.source.get();
        if !source.is_null() {
            let anchor = visible_character(source);
            SendMessageW(source, EM_SETZOOM, self.zoom.get(), 100);
            restore_character(source, anchor);
        }
        read_surface::zoom(
            self.reader.get(),
            self.zoom.get(),
            self.session.borrow().center_lock.unwrap_or(true),
        );
    }

    unsafe fn view_media(&self, hwnd: HWND, index: usize) {
        let text = self.source_text();
        let deck = crate::projection::media_deck(&text, &self.document.borrow().step_positions);
        if let Some(deck) = deck {
            let colors = self.colors();
            presenter::open_at(
                hwnd,
                deck,
                self.media_origin(),
                self.media_palette(),
                [colors.canvas, colors.text, colors.accent],
                index,
                true,
            );
        } else {
            message(hwnd, "This note has no images or diagrams.", MB_OK);
        }
    }

    unsafe fn reader_menu(&self, hwnd: HWND, at: LPARAM) {
        let x = at as i16 as i32;
        let y = (at >> 16) as i16 as i32;
        let colors = self.colors();
        // What is under the pointer comes first, as in GTK's reader menu.
        let copyables = read_surface::copyables(self.reader.get(), POINT { x, y });
        let mut items = Vec::new();
        for copyable in &copyables {
            match copyable {
                read_surface::Copyable::Image { svg, .. } => {
                    items.push(menu::Item::new(READER_COPY_IMAGE, "Copy image").icon(Icon::Image));
                    if svg.is_some() {
                        items
                            .push(menu::Item::new(READER_COPY_SVG, "Copy as SVG").icon(Icon::Code));
                    }
                }
                read_surface::Copyable::Tex(_) => {
                    items.push(menu::Item::new(READER_COPY_TEX, "Copy TeX").icon(Icon::Formula))
                }
                read_surface::Copyable::Table(_) => items.push(
                    menu::Item::new(READER_COPY_TABLE, "Copy table as Markdown").icon(Icon::Table),
                ),
                read_surface::Copyable::Code(_) => {
                    items.push(menu::Item::new(READER_COPY_CODE, "Copy code").icon(Icon::Code))
                }
            }
        }
        let has_media = self.document.borrow().text().contains("![");
        let general = [
            menu::Item::new(READER_COPY, "Copy")
                .icon(Icon::Copy)
                .shortcut("Ctrl+C")
                .enabled(read_surface::has_selection(self.reader.get())),
            menu::Item::new(READER_SELECT_ALL, "Select all")
                .icon(Icon::SelectAll)
                .shortcut("Ctrl+A"),
            menu::Item::new(FIND, "Find in note")
                .icon(Icon::Find)
                .shortcut("Ctrl+F"),
            menu::Item::new(VIEW_MEDIA, "View media…")
                .icon(Icon::Image)
                .enabled(has_media),
            menu::Item::new(WORDS, "Word count").icon(Icon::Words),
        ];
        let grouped = !items.is_empty();
        for (index, item) in general.into_iter().enumerate() {
            items.push(if index == 0 && grouped {
                item.group()
            } else {
                item
            });
        }
        let action = menu::show(
            hwnd,
            RECT {
                left: x,
                top: y,
                right: x,
                bottom: y,
            },
            &items,
            menu::Style {
                background: colors.surface,
                selected: colors.tabs,
                ink: colors.text,
                font: self.font.get(),
            },
        );
        match action {
            READER_COPY => {
                SendMessageW(self.reader.get(), WM_COPY, 0, 0);
                read_surface::toast(self.reader.get(), "Copied");
            }
            READER_SELECT_ALL => read_surface::select_all(self.reader.get()),
            READER_COPY_IMAGE | READER_COPY_SVG | READER_COPY_TEX | READER_COPY_TABLE
            | READER_COPY_CODE => {
                for copyable in &copyables {
                    match (action, copyable) {
                        (READER_COPY_IMAGE, read_surface::Copyable::Image { png, .. }) => {
                            crate::clipboard::write_image(hwnd, png, None);
                        }
                        (READER_COPY_SVG, read_surface::Copyable::Image { svg: Some(svg), .. }) => {
                            crate::clipboard::write_svg(hwnd, svg);
                        }
                        (READER_COPY_TEX, read_surface::Copyable::Tex(text))
                        | (READER_COPY_TABLE, read_surface::Copyable::Table(text))
                        | (READER_COPY_CODE, read_surface::Copyable::Code(text)) => {
                            crate::clipboard::write_text(hwnd, text);
                        }
                        _ => continue,
                    }
                    read_surface::toast(self.reader.get(), "Copied");
                    break;
                }
            }
            0 => {}
            command => {
                SendMessageW(hwnd, WM_COMMAND, command, 0);
            }
        }
    }

    unsafe fn step_action(&self, hwnd: HWND, source: usize, action: isize) {
        let Some(deck) = crate::projection::deck_at(&self.source_text(), source) else {
            return;
        };
        let current = self
            .document
            .borrow()
            .step_positions
            .get(&source)
            .copied()
            .unwrap_or(0);
        if action == 0 {
            let colors = self.colors();
            presenter::open_at(
                hwnd,
                deck,
                self.media_origin(),
                self.media_palette(),
                [colors.canvas, colors.text, colors.accent],
                current,
                false,
            );
        } else {
            let next = (current as isize + action).clamp(0, deck.steps.len() as isize - 1) as usize;
            self.document
                .borrow_mut()
                .step_positions
                .insert(source, next);
            self.render();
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
        if let Ok(mut folder) = read_surface::NOTE_DIR.lock() {
            *folder = self.document.borrow().path().and_then(Path::parent).map(Path::to_owned);
        }
        if let Ok(mut folder) = read_surface::WORKSPACE_DIR.lock() {
            *folder = self.session.borrow().workspace.clone();
        }
        let title = format!("{} · Reze", label(&self.document.borrow()));
        SetWindowTextW(parent, wide(&title).as_ptr());
    }

    unsafe fn save(&self, parent: HWND, save_as: bool) {
        let text = self.source_text();
        let use_new_path = save_as || self.document.borrow().file.is_none();
        let result = if use_new_path {
            let Some(path) = choose_file(parent, true) else {
                return;
            };
            let first = self.document.borrow().file.is_none();
            let created = storage::create(&path, text.clone(), self.document.borrow().file.as_ref());
            // A note's first save takes the pictures it was given while
            // unsaved. They are read from its text, so a note restored from
            // drafts after a restart takes them too.
            match (created, crate::session::new_note_folder()) {
                (Ok(mut note), Some(folder)) if first => {
                    let others: Vec<String> = self
                        .inactive
                        .borrow()
                        .iter()
                        .filter_map(|other| other.draft.clone().or_else(|| other.file.as_ref().map(|file| file.markdown().to_owned())))
                        .collect();
                    let pictures = storage::untitled_pictures(&folder, &text, &others);
                    if !pictures.is_empty() {
                        let adopted = storage::adopt_untitled_assets(&mut note, &folder, &pictures)
                            .and_then(|()| if matches!(note.note.as_ref(), smd_portable::Note::Portable { .. }) { note.save(text) } else { Ok(()) });
                        if let Err(error) = adopted {
                            message(parent, &format!("Could not move the note’s images. {error:#}"), MB_OK | MB_ICONERROR);
                        }
                    }
                    Ok(Some(note))
                }
                (created, _) => created.map(Some),
            }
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

pub(crate) unsafe fn choose_workspace(parent: HWND) -> Option<PathBuf> {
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

/// GTK's limit for one drop or paste of image files.
const MAX_DROPPED_IMAGES: usize = 24;

fn read_image_file(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() || smd_portable::asset_mime(&path.to_string_lossy()).is_none() {
        return Err(std::io::Error::other("Drop an image file."));
    }
    let mut bytes = Vec::new();
    file.take((smd_portable::MAX_IMAGE + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > smd_portable::MAX_IMAGE {
        return Err(std::io::Error::other("Images up to 25 MB can be added to a note."));
    }
    Ok(bytes)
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
    fn source(color: u32, mode: Mode, reading_size: u32) -> Self {
        let family = if mode == Mode::Live {
            crate::fonts::body()
        } else {
            "JetBrains Mono"
        };
        let mut face = [0; 32];
        for (slot, unit) in face.iter_mut().zip(family.encode_utf16()) {
            *slot = unit;
        }
        Self {
            size: std::mem::size_of::<Self>() as u32,
            mask: CFM_COLOR | CFM_FACE | CFM_SIZE,
            effects: 0,
            height: if mode == Mode::Live {
                (reading_size * 15) as i32
            } else {
                216
            },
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

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn message(parent: HWND, text: &str, style: u32) -> i32 {
    let text = crate::i18n::tr(text);
    let window = (GetWindowLongPtrW(parent, GWLP_USERDATA) as *const Window).as_ref();
    let colors = window.map_or_else(
        || palette_from(accents::roles(accents::SYSTEM, None, None, false)),
        Window::colors,
    );
    let font = window.map_or(null_mut(), |window| window.font.get());
    prompt::show(
        parent,
        text,
        style & 0x0f == MB_YESNO,
        prompt::Style {
            background: colors.canvas,
            surface: colors.surface,
            text: colors.text,
            accent: colors.accent,
            on_accent: colors.on_accent,
            font,
        },
    )
}

unsafe fn choose_file(parent: HWND, save: bool) -> Option<PathBuf> {
    let folder = save.then(crate::session::new_note_folder).flatten();
    file_dialog_in(
        parent,
        save,
        "Reze notes\0*.md;*.reze;*.fmd;*.smd;*.markdown\0All files\0*.*\0\0",
        "md",
        folder.as_deref(),
        None,
    )
}

pub(crate) unsafe fn file_dialog(
    parent: HWND,
    save: bool,
    filter: &str,
    suffix: &str,
) -> Option<PathBuf> {
    file_dialog_in(parent, save, filter, suffix, None, None)
}

unsafe fn file_dialog_in(
    parent: HWND,
    save: bool,
    filter: &str,
    suffix: &str,
    folder: Option<&Path>,
    name: Option<&str>,
) -> Option<PathBuf> {
    let initial = folder.map(|folder| wide(&folder.to_string_lossy()));
    let mut file = vec![0_u16; 32_768];
    // A suggested name, as GTK's save sheet: the note's own, with the new suffix.
    if let Some(name) = name {
        for (slot, unit) in file.iter_mut().zip(name.encode_utf16().take(32_000)) {
            *slot = unit;
        }
    }
    let filters = wide(filter);
    let suffix = wide(suffix);
    let mut options = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: parent,
        lpstrFilter: filters.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrDefExt: suffix.as_ptr(),
        lpstrInitialDir: initial.as_ref().map_or(null(), |folder| folder.as_ptr()),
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

unsafe fn draw_tab_label(hdc: HDC, name: &[u16], mut rect: RECT, flags: u32) {
    DrawTextW(
        hdc,
        name.as_ptr(),
        -1,
        &mut rect,
        flags | DT_NOPREFIX | DT_VCENTER | DT_SINGLELINE,
    );
}

unsafe extern "system" fn tabs_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let Some(window) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window).as_ref() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let parent = GetParent(hwnd);
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            window.draw_tabs(hwnd, dc);
            EndPaint(hwnd, &paint);
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(hwnd, null(), 0);
        }
        WM_GETDLGCODE => return DLGC_WANTARROWS as isize,
        WM_KEYDOWN if matches!(wparam, 0x25 | 0x27 | 0x24 | 0x23) => {
            let active = window.active.get();
            let last = window.inactive.borrow().len();
            let index = match wparam {
                0x25 => active.saturating_sub(1),
                0x27 => (active + 1).min(last),
                0x24 => 0,
                _ => last,
            };
            window.select(parent, index);
            SetFocus(hwnd);
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            let point = POINT {
                x: lparam as i16 as i32,
                y: (lparam >> 16) as i16 as i32,
            };
            let (tabs, plus) = window.tab_rects(hwnd);
            if let Some((index, rect)) = tabs.iter().find(|(_, rect)| PtInRect(rect, point) != 0) {
                if msg == WM_MBUTTONDOWN || point.x >= rect.right - window.scale(hwnd, 36) {
                    window.close_tab_at(parent, *index);
                } else {
                    window.select(parent, *index);
                }
            } else if msg == WM_LBUTTONDOWN && PtInRect(&plus, point) != 0 {
                window.new_tab(parent);
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    0
}

unsafe extern "system" fn tooltip_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TrackMouseEvent, TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT,
    };
    let window = &*(state as *const Window);
    let tip = window.tooltip.get();
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(tooltip_proc), id);
        }
        WM_MOUSEMOVE if IsWindowVisible(tip) == 0 => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_HOVER | TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 460,
            };
            TrackMouseEvent(&mut track);
        }
        WM_MOUSEHOVER => {
            let colors = window.colors();
            tips::show(tip, hwnd, colors.surface, colors.text, window.font.get());
        }
        WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_KILLFOCUS => {
            ShowWindow(tip, SW_HIDE);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// What the window shows, as an image no wider than `width`, for agents.
unsafe fn capture_view(hwnd: HWND, width: u32, jpeg: bool) -> Result<(Vec<u8>, u32, u32), String> {
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    let (w, h) = (client.right.max(1), client.bottom.max(1));
    let screen = GetDC(hwnd);
    let memory = CreateCompatibleDC(screen);
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = std::mem::size_of_val(&info.bmiHeader) as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    let mut bits = null_mut();
    let bitmap = CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bitmap.is_null() || bits.is_null() {
        DeleteDC(memory);
        ReleaseDC(hwnd, screen);
        return Err("Could not capture the view".into());
    }
    let previous = SelectObject(memory, bitmap);
    // PW_CLIENTONLY | PW_RENDERFULLCONTENT: includes GPU-drawn content.
    if windows_sys::Win32::Storage::Xps::PrintWindow(hwnd, memory, 3) == 0 {
        BitBlt(memory, 0, 0, w, h, screen, 0, 0, SRCCOPY);
    }
    let pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for pixel in pixels.chunks_exact(4) {
        rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
    SelectObject(memory, previous);
    DeleteObject(bitmap);
    DeleteDC(memory);
    ReleaseDC(hwnd, screen);
    let mut image =
        image::RgbImage::from_raw(w as u32, h as u32, rgb).ok_or("Could not capture the view")?;
    if image.width() > width {
        let height = (image.height() as u64 * width as u64 / image.width() as u64).max(1) as u32;
        image =
            image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle);
    }
    let mut data = Vec::new();
    let format = if jpeg {
        image::ImageFormat::Jpeg
    } else {
        image::ImageFormat::Png
    };
    image
        .write_to(&mut std::io::Cursor::new(&mut data), format)
        .map_err(|error| error.to_string())?;
    Ok((data, image.width(), image.height()))
}

unsafe fn frame_border(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd).max(96);
    GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

/// Hover for every toolbar button; Maximize lets its hits through to the
/// window, which answers HTMAXBUTTON for Windows 11's snap layouts.
unsafe extern "system" fn hover_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    let window = &*(state as *const Window);
    let button = GetDlgCtrlID(hwnd) as usize;
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(hover_proc), id);
        }
        WM_NCHITTEST if button == MAXIMIZE && window.fullscreen.get().is_none() => {
            return HTTRANSPARENT as isize;
        }
        WM_MOUSEMOVE if window.hovered.get() != button => {
            window.hover(GetParent(hwnd), button);
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
        }
        WM_MOUSELEAVE if window.hovered.get() == button => {
            window.hover(GetParent(hwnd), 0);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}

/// Fullscreen's study bar: the note's name, then save, export, exit and
/// the centre lock, as GTK's.
unsafe extern "system" fn study_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    if msg == WM_NCCREATE {
        let create = &*(l as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let Some(window) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window).as_ref() else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    let parent = GetParent(hwnd);
    let point = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    let hit = || {
        window
            .study_buttons(hwnd)
            .into_iter()
            .find(|(_, rect)| PtInRect(rect, point) != 0)
            .map_or(0, |(id, _)| id)
    };
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint);
            let mut client = RECT::default();
            GetClientRect(hwnd, &mut client);
            let colors = window.colors();
            let buttons = window.study_buttons(hwnd);
            let hovered = window.study_hover.get();
            let locked = window.session.borrow().center_lock.unwrap_or(true);
            let fill = |id: usize| {
                if id == hovered {
                    Some(mix(colors.surface_low, colors.text, 9))
                } else if id == CENTER_LOCK && locked {
                    Some(colors.secondary)
                } else {
                    None
                }
            };
            let painted = window
                .chrome
                .get_or_init(|| chrome::Canvas::new().ok())
                .as_ref()
                .is_some_and(|canvas| {
                    canvas
                        .paint(hdc, client, colors.surface_low, |canvas| {
                            for &(id, rect) in &buttons {
                                if let Some(color) = fill(id) {
                                    canvas.pill(rect, color, None);
                                }
                            }
                            canvas.rounded(
                                RECT {
                                    top: client.bottom - 1,
                                    ..client
                                },
                                0.0,
                                mix(colors.surface_low, colors.outline, 40),
                                None,
                            );
                        })
                        .is_ok()
                });
            if !painted {
                let brush = CreateSolidBrush(colors.surface_low);
                FillRect(hdc, &client, brush);
                DeleteObject(brush);
            }
            let previous = SelectObject(hdc, window.font.get());
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, colors.text);
            let title = wide(&label(&window.document.borrow()));
            let mut rect = RECT {
                left: window.scale(hwnd, 20),
                right: buttons.last().map_or(client.right, |(_, r)| r.left)
                    - window.scale(hwnd, 12),
                ..client
            };
            DrawTextW(
                hdc,
                title.as_ptr(),
                -1,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            for &(id, rect) in &buttons {
                let icon = match id {
                    SAVE => Icon::Save,
                    EXPORT_MENU => Icon::Export,
                    FULLSCREEN => Icon::ExitFullscreen,
                    _ if locked => Icon::Lock,
                    _ => Icon::Unlock,
                };
                let (background, ink) = match fill(id) {
                    Some(color) if id == CENTER_LOCK && locked && id != hovered => {
                        (color, colors.on_secondary)
                    }
                    Some(color) => (color, colors.text),
                    None => (colors.surface_low, colors.text),
                };
                let size = window.scale(hwnd, 22);
                window.icons.borrow_mut().draw(
                    icon,
                    hdc,
                    (rect.left + rect.right - size) / 2,
                    (rect.top + rect.bottom - size) / 2,
                    size,
                    ink,
                    background,
                );
            }
            SelectObject(hdc, previous);
            EndPaint(hwnd, &paint);
            return 0;
        }
        WM_MOUSEMOVE => {
            KillTimer(parent, STUDY_TIMER);
            let over = hit();
            if window.study_hover.replace(over) != over {
                InvalidateRect(hwnd, null(), 0);
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
            return 0;
        }
        WM_MOUSELEAVE => {
            window.study_hover.set(0);
            InvalidateRect(hwnd, null(), 0);
            SetTimer(parent, STUDY_TIMER, 2200, None);
            return 0;
        }
        WM_LBUTTONUP => {
            let id = hit();
            if id != 0 {
                SendMessageW(parent, WM_COMMAND, id, 0);
                InvalidateRect(hwnd, null(), 0);
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}

unsafe extern "system" fn zoom_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    subclass: usize,
    state: usize,
) -> LRESULT {
    let window = &*(state as *const Window);
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(zoom_proc), subclass);
        }
        WM_GETDLGCODE => return DLGC_WANTARROWS as isize,
        WM_KEYDOWN if matches!(w, 0x25 | 0x27 | 0x24 | 0x23) => {
            let next = match w {
                0x25 => window.zoom.get().saturating_sub(5),
                0x27 => window.zoom.get() + 5,
                0x24 => 40,
                _ => 300,
            };
            window.set_zoom(next);
            return 0;
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE if msg == WM_LBUTTONDOWN || window.zoom_drag.get() => {
            if msg == WM_LBUTTONDOWN {
                SetFocus(hwnd);
                SetCapture(hwnd);
                window.zoom_drag.set(true);
            }
            let mut area = RECT::default();
            GetClientRect(hwnd, &mut area);
            let width = area.right.max(1);
            let point = (l as i16 as i32).clamp(0, width);
            window.set_zoom(40 + ((point * 260 + width / 2) / width) as usize);
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        WM_LBUTTONUP if window.zoom_drag.get() => {
            ReleaseCapture();
            return 0;
        }
        WM_CAPTURECHANGED => {
            window.zoom_drag.set(false);
            InvalidateRect(hwnd, null(), 0);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}

const BAR_TIMER: usize = 0x5BA2;
const AUTOSAVE_TIMER: usize = 0x5BA3;
const DRAFT_TIMER: usize = 0x5BA4;
const EM_LINEFROMCHAR: u32 = 0x00C9;

/// Rich Edit's own spell checking (Windows 8 and later), as GTK's switch.
unsafe fn apply_spell_check(source: HWND, on: bool) {
    const EM_SETLANGOPTIONS: u32 = WM_USER + 120;
    const EM_GETLANGOPTIONS: u32 = WM_USER + 121;
    const EM_SETEDITSTYLE: u32 = WM_USER + 204;
    const IMF_SPELLCHECKING: isize = 0x0800;
    const SES_USECTF: usize = 0x0001_0000;
    if source.is_null() {
        return;
    }
    if on {
        SendMessageW(source, EM_SETEDITSTYLE, SES_USECTF, SES_USECTF as isize);
    }
    let options = SendMessageW(source, EM_GETLANGOPTIONS, 0, 0);
    let options = if on { options | IMF_SPELLCHECKING } else { options & !IMF_SPELLCHECKING };
    SendMessageW(source, EM_SETLANGOPTIONS, 0, options);
}

/// Typewriter scrolling: keep the caret's line in the middle of the view.
unsafe fn typewriter(hwnd: HWND) {
    let Some((.., first, _, _)) = editor_bar(hwnd) else {
        return;
    };
    let caret = SendMessageW(hwnd, EM_LINEFROMCHAR, usize::MAX, 0);
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    let mut bottom = POINTL { x: 4, y: client.bottom - 1 };
    let at = SendMessageW(hwnd, EM_CHARFROMPOS, 0, &mut bottom as *mut POINTL as isize);
    let visible = (SendMessageW(hwnd, EM_EXLINEFROMCHAR, 0, at) - first + 1).max(1);
    let target = (caret - visible / 2).max(0);
    if target != first {
        SendMessageW(hwnd, EM_LINESCROLL, 0, target - first);
    }
}
const EM_GETLINECOUNT: u32 = 0x00BA;
const EM_EXSETSEL_BAR: u32 = WM_USER + 55;
const EM_SETSCROLLPOS_BAR: u32 = WM_USER + 222;
const EM_GETSCROLLPOS_SYNC: u32 = WM_USER + 221;
const BAR_HOLD_MS: u32 = 1200;

/// Track and thumb of the editor's overlay scrollbar, in client pixels:
/// (zone left, thumb top, thumb length, first line, last first line, track).
unsafe fn editor_bar(hwnd: HWND) -> Option<(i32, i32, i32, isize, isize, i32)> {
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let px = |value: i32| value * dpi / 96;
    let lines = SendMessageW(hwnd, EM_GETLINECOUNT, 0, 0);
    let first = SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0);
    let mut bottom = POINTL { x: px(4), y: client.bottom - 1 };
    let at = SendMessageW(hwnd, EM_CHARFROMPOS, 0, &mut bottom as *mut POINTL as isize);
    let last = SendMessageW(hwnd, EM_EXLINEFROMCHAR, 0, at);
    let visible = (last - first + 1).max(1);
    if lines <= visible || client.bottom < px(80) {
        return None;
    }
    let maximum = (lines - visible).max(1);
    let inset = px(6);
    let track = client.bottom - 2 * inset;
    let length = ((track as isize * visible / lines) as i32).max(px(36)).min(track);
    let top = inset + ((track - length) as isize * first.min(maximum) / maximum) as i32;
    Some((client.right - px(16), top, length, first, maximum, track))
}

unsafe fn invalidate_editor_bar(hwnd: HWND) {
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    client.left = client.right - 16 * GetDpiForWindow(hwnd).max(96) as i32 / 96;
    InvalidateRect(hwnd, &client, 0);
}

unsafe fn editor_bar_visible(window: &Window) -> bool {
    window.bar_drag.get().is_some()
        || window.bar_hover.get()
        || window
            .bar_seen
            .get()
            .is_some_and(|seen| seen.elapsed().as_millis() < u128::from(BAR_HOLD_MS))
}

unsafe fn paint_editor_bar(window: &Window, hwnd: HWND) {
    if !editor_bar_visible(window) {
        return;
    }
    let Some((zone, top, length, ..)) = editor_bar(hwnd) else {
        return;
    };
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let wide = window.bar_hover.get() || window.bar_drag.get().is_some();
    let width = (if wide { 10 } else { 6 }) * dpi / 96;
    let colors = window.colors();
    let tone = mix(colors.canvas, colors.text, if wide { 55 } else { 42 });
    let dc = GetDC(hwnd);
    let brush = CreateSolidBrush(tone);
    let old_brush = SelectObject(dc, brush as _);
    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let left = zone + (16 * dpi / 96 - width) / 2;
    RoundRect(dc, left, top, left + width + 1, top + length + 1, width, width);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    DeleteObject(brush as _);
    ReleaseDC(hwnd, dc);
}

/// The scrollbar's own mouse handling; `Some` swallows the message.
unsafe fn editor_bar_message(window: &Window, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    match msg {
        WM_TIMER if wparam == BAR_TIMER => {
            KillTimer(hwnd, BAR_TIMER);
            if !editor_bar_visible(window) {
                invalidate_editor_bar(hwnd);
            }
            Some(0)
        }
        WM_LBUTTONDOWN => {
            let (zone, top, length, ..) = editor_bar(hwnd)?;
            if x < zone {
                return None;
            }
            let grab = if (top..top + length).contains(&y) { y - top } else { length / 2 };
            window.bar_drag.set(Some(grab));
            SetCapture(hwnd);
            editor_bar_drag(window, hwnd, y);
            Some(0)
        }
        WM_MOUSEMOVE => {
            if window.bar_drag.get().is_some() {
                editor_bar_drag(window, hwnd, y);
                return Some(0);
            }
            let over = editor_bar(hwnd).is_some_and(|(zone, ..)| x >= zone);
            if over != window.bar_hover.get() {
                window.bar_hover.set(over);
                if !over {
                    window.bar_seen.set(Some(std::time::Instant::now()));
                    SetTimer(hwnd, BAR_TIMER, BAR_HOLD_MS, None);
                }
                invalidate_editor_bar(hwnd);
            }
            over.then_some(0)
        }
        WM_LBUTTONUP if window.bar_drag.get().is_some() => {
            window.bar_drag.set(None);
            ReleaseCapture();
            window.bar_seen.set(Some(std::time::Instant::now()));
            SetTimer(hwnd, BAR_TIMER, BAR_HOLD_MS, None);
            invalidate_editor_bar(hwnd);
            Some(0)
        }
        WM_SETCURSOR => {
            let mut point = POINT::default();
            GetCursorPos(&mut point);
            ScreenToClient(hwnd, &mut point);
            let over = window.bar_drag.get().is_some()
                || editor_bar(hwnd).is_some_and(|(zone, ..)| point.x >= zone);
            over.then(|| {
                SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
                1
            })
        }
        _ => None,
    }
}

unsafe fn editor_bar_drag(window: &Window, hwnd: HWND, y: i32) {
    let Some((_, _, length, first, maximum, track)) = editor_bar(hwnd) else {
        return;
    };
    let grab = window.bar_drag.get().unwrap_or(length / 2);
    let inset = 6 * GetDpiForWindow(hwnd).max(96) as i32 / 96;
    let room = (track - length).max(1);
    let target = ((y - grab - inset).clamp(0, room) as isize * maximum + room as isize / 2) / room as isize;
    if target != first {
        SendMessageW(hwnd, EM_LINESCROLL, 0, target - first);
        SetTimer(GetParent(hwnd), LIVE_SCROLL_TIMER, 100, None);
    }
    invalidate_editor_bar(hwnd);
}

/// After the editor handled a message: draw the thumb over a fresh paint,
/// and show it for a moment whenever the view moved.
unsafe fn editor_bar_after(window: &Window, hwnd: HWND, msg: u32) {
    if msg == WM_PAINT {
        paint_editor_bar(window, hwnd);
        return;
    }
    if matches!(msg, WM_KEYDOWN | WM_CHAR) && window.session.borrow().preferences.typewriter {
        typewriter(hwnd);
    }
    if !matches!(
        msg,
        WM_MOUSEWHEEL | WM_KEYDOWN | WM_CHAR | WM_VSCROLL | WM_SIZE | WM_MOUSEMOVE | WM_SETTEXT
            | EM_LINESCROLL | EM_SCROLLCARET | EM_SETSEL | EM_EXSETSEL_BAR | EM_SETSCROLLPOS_BAR | EM_REPLACESEL
    ) {
        return;
    }
    let first = SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0);
    if first != window.bar_line.get() {
        window.bar_line.set(first);
        window.bar_seen.set(Some(std::time::Instant::now()));
        SetTimer(hwnd, BAR_TIMER, BAR_HOLD_MS, None);
        invalidate_editor_bar(hwnd);
    }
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
        // Source pastes text as it is, but an image still becomes a picture.
        let handled = if window.mode.get() == Mode::Source { window.paste_image() } else { window.paste() };
        if !handled {
            SendMessageW(hwnd, EM_PASTESPECIAL, CF_UNICODETEXT as usize, 0);
        }
        return 0;
    }
    let window = &*(state as *const Window);
    match msg {
        read_surface::EMBED_HEIGHT => {
            window.embed_height(wparam as HWND, lparam as i32);
            return 0;
        }
        read_surface::EMBED_CLICK => {
            window.embed_click(wparam as HWND);
            return 0;
        }
        read_surface::EMBED_STEP => {
            window.embed_step(GetParent(hwnd), wparam as HWND, lparam);
            return 0;
        }
        read_surface::EMBED_MEDIA => {
            window.embed_media(GetParent(hwnd), wparam as HWND, lparam as usize);
            return 0;
        }
        // An embedded surface's link (Ctrl+click), for the window to open.
        read_surface::READER_LINK => {
            PostMessageW(GetParent(hwnd), read_surface::READER_LINK, 0, 0);
            return 0;
        }
        FIND_DOCUMENT_READY | READER_MENU | READER_MEDIA | READER_STEP | READER_RUN => return 0,
        _ => {}
    }
    if let Some(result) = editor_bar_message(window, hwnd, msg, wparam, lparam) {
        return result;
    }
    if msg == WM_LBUTTONDOWN
        && window.live_click(
            hwnd,
            (lparam & 0xffff) as i16 as i32,
            ((lparam >> 16) & 0xffff) as i16 as i32,
            wparam & 0x0008 != 0,
        )
    {
        return 0;
    }
    let result = DefSubclassProc(hwnd, msg, wparam, lparam);
    if window.mode.get() == Mode::Live && !window.populating.get() {
        if matches!(
            msg,
            WM_MOUSEWHEEL | WM_VSCROLL | WM_KEYDOWN | WM_CHAR | WM_SIZE | WM_TIMER | WM_SETTEXT | WM_PASTE | WM_UNDO
                | EM_UNDO | EM_REDO | EM_SETRECTNP | EM_LINESCROLL | EM_SCROLLCARET | EM_SETSCROLLPOS_BAR | EM_REPLACESEL
                | WM_LBUTTONUP
        ) || (msg == WM_MOUSEMOVE && wparam & 1 != 0)
        {
            window.place_embeds();
        }
        // Rules, bullets and task boxes over a fresh paint, and again after
        // typing, which Rich Edit draws straight to the screen.
        if matches!(msg, WM_PAINT | WM_CHAR | WM_KEYDOWN | WM_MOUSEWHEEL | WM_VSCROLL | EM_REPLACESEL) {
            if let (Ok(live), Ok(mut art)) = (window.live.try_borrow(), window.live_art.try_borrow_mut()) {
                if let Some(projection) = live.as_ref() {
                    projection.paint(hwnd, &mut art);
                }
            }
        }
    }
    editor_bar_after(window, hwnd, msg);
    if window.mode.get() == Mode::Split && hwnd == window.source.get() {
        // Input in the source makes it lead Split's scrolling; the reader
        // follows whenever the source's view moves.
        if matches!(msg, WM_MOUSEWHEEL | WM_KEYDOWN | WM_CHAR | WM_LBUTTONDOWN | WM_VSCROLL) {
            window.split_reader_leads.set(false);
        }
        let moves = matches!(
            msg,
            WM_MOUSEWHEEL | WM_VSCROLL | WM_KEYDOWN | WM_CHAR | WM_SIZE | WM_TIMER | WM_MOUSEMOVE | WM_LBUTTONUP
                | EM_LINESCROLL | EM_SCROLLCARET | EM_REPLACESEL | WM_PASTE | WM_UNDO | EM_UNDO | EM_REDO
        );
        if moves && !window.split_reader_leads.get() && !window.split_busy.get() && !window.populating.get() {
            let mut at = POINT::default();
            SendMessageW(hwnd, EM_GETSCROLLPOS_SYNC, 0, (&mut at as *mut POINT) as isize);
            if at.y != window.split_source_y.get() {
                window.split_follow(false);
            }
        }
    }
    if matches!(msg, WM_MOUSEWHEEL | WM_VSCROLL) || (msg == WM_KEYDOWN && matches!(wparam as u16, 0x21..=0x28)) {
        let window = &*(state as *const Window);
        if matches!(window.mode.get(), Mode::Live | Mode::Source | Mode::Split) {
            SetTimer(GetParent(hwnd), LIVE_SCROLL_TIMER, 100, None);
        }
    }
    result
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
        WM_SIZE => {
            window.layout(hwnd);
            InvalidateRect(GetDlgItem(hwnd, MAXIMIZE as i32), null(), 0);
        }
        // The toolbar row is the title bar: the client area takes the
        // caption, and the side and bottom frames stay the system's.
        WM_NCCALCSIZE if wparam != 0 => {
            if window.fullscreen.get().is_some() {
                return 0;
            }
            let params = &mut *(lparam as *mut NCCALCSIZE_PARAMS);
            let top = params.rgrc[0].top;
            let result = DefWindowProcW(hwnd, msg, wparam, lparam);
            if result != 0 {
                return result;
            }
            params.rgrc[0].top = top
                + if IsZoomed(hwnd) != 0 {
                    frame_border(hwnd)
                } else {
                    0
                };
            return 0;
        }
        WM_NCHITTEST if window.fullscreen.get().is_none() => {
            let hit = DefWindowProcW(hwnd, msg, wparam, lparam);
            if hit != HTCLIENT as isize {
                return hit;
            }
            let mut point = POINT {
                x: lparam as i16 as i32,
                y: (lparam >> 16) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut point);
            let mut client = RECT::default();
            GetClientRect(hwnd, &mut client);
            let border = frame_border(hwnd);
            if IsZoomed(hwnd) == 0 && point.y < border {
                return if point.x < border * 2 {
                    HTTOPLEFT
                } else if point.x >= client.right - border * 2 {
                    HTTOPRIGHT
                } else {
                    HTTOP
                } as isize;
            }
            // Maximize answers as the system's own button, so Windows 11
            // offers its snap layouts on hover.
            let mut button = RECT::default();
            GetWindowRect(GetDlgItem(hwnd, MAXIMIZE as i32), &mut button);
            let mut screen = point;
            ClientToScreen(hwnd, &mut screen);
            if PtInRect(&button, screen) != 0 {
                return HTMAXBUTTON as isize;
            }
            if point.y < window.scale(hwnd, 64) {
                return HTCAPTION as isize;
            }
            return HTCLIENT as isize;
        }
        WM_NCMOUSEMOVE => {
            let over = if wparam == HTMAXBUTTON as usize {
                MAXIMIZE
            } else {
                0
            };
            window.hover(hwnd, over);
            if over != 0 {
                let mut track = windows_sys::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<
                        windows_sys::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT,
                    >() as u32,
                    dwFlags: windows_sys::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE
                        | windows_sys::Win32::UI::Input::KeyboardAndMouse::TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                windows_sys::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut track);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_NCMOUSELEAVE => {
            if window.hovered.get() == MAXIMIZE {
                window.hover(hwnd, 0);
            }
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam == HTMAXBUTTON as usize => return 0,
        WM_NCLBUTTONUP if wparam == HTMAXBUTTON as usize => {
            ShowWindow(
                hwnd,
                if IsZoomed(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                },
            );
            return 0;
        }
        WM_MOUSEMOVE => {
            if window.hovered.get() != 0 {
                window.hover(hwnd, 0);
            }
        }
        WM_TIMER if wparam == STUDY_TIMER => {
            KillTimer(hwnd, STUDY_TIMER);
            if !window.over_study() {
                window.show_study(hwnd, false);
            }
        }
        WM_TIMER if wparam == STUDY_SLIDE_TIMER => window.slide_study(hwnd),
        WM_TIMER if wparam == MODE_TIMER => window.pop_mode(hwnd),
        WM_TIMER if wparam == SIDEBAR_TIMER => window.sidebar_frame(hwnd),
        WM_ACTIVATE => {
            InvalidateRect(window.reader.get(), null(), 0);
            if wparam & 0xffff != 0 {
                window.check_disk(hwnd);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_SYSCOLORCHANGE | WM_SETTINGCHANGE => {
            window.apply_theme(hwnd);
            if matches!(window.mode.get(), Mode::Read | Mode::Split) {
                window.render();
            }
        }
        TREE_READY => window.show_workspace(),
        WORKSPACE_OPEN => {
            if let Some(path) = sidebar::path(window.tree.get(), wparam) {
                window.open(hwnd, path);
            }
        }
        EXPORT_DONE => window.finish_export(hwnd),
        AGENT_REQUEST if lparam != 0 => {
            let request = Box::from_raw(lparam as *mut crate::bridge::Request);
            let _ = request
                .reply
                .send(window.agent_request(hwnd, &request.payload));
        }
        WM_GETMINMAXINFO if lparam != 0 => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            info.ptMinTrackSize.x = window.scale(hwnd, 945);
            info.ptMinTrackSize.y = window.scale(hwnd, 390);
        }
        WM_DPICHANGED => {
            let font = chrome_font(hwnd);
            if !font.is_null() {
                SendMessageW(window.source.get(), WM_SETFONT, font as usize, 1);
                SendMessageW(
                    GetDlgItem(hwnd, FIND_ENTRY as i32),
                    WM_SETFONT,
                    font as usize,
                    1,
                );
                sidebar::theme(window.tree.get(), window.sidebar_colors(), font);
                DeleteObject(window.font.replace(font));
                window.style_editor(window.mode.get());
            }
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
                let chrome = RECT {
                    bottom: window.scale(hwnd, 184),
                    ..rect
                };
                let brush = CreateSolidBrush(colors.surface_low);
                FillRect(wparam as HDC, &chrome, brush);
                DeleteObject(brush);
                let band = RECT {
                    top: window.scale(hwnd, 68),
                    bottom: window.scale(hwnd, 116),
                    ..rect
                };
                let brush = CreateSolidBrush(colors.tabs);
                FillRect(wparam as HDC, &band, brush);
                DeleteObject(brush);
                let divider = RECT {
                    top: chrome.bottom - window.scale(hwnd, 1),
                    ..chrome
                };
                let brush = CreateSolidBrush(mix(colors.surface_low, colors.outline, 40));
                FillRect(wparam as HDC, &divider, brush);
                DeleteObject(brush);
            }
            window.paint_find(hwnd, wparam as HDC);
            return 1;
        }
        WM_NOTIFY if lparam != 0 => {
            let header = &*(lparam as *const NMHDR);
            if header.idFrom == EDIT && header.code == 0x0702 && !window.populating.get() {
                window.highlight_reader();
                if matches!(window.mode.get(), Mode::Live | Mode::Source | Mode::Split) && !window.live_needs_parse.get() {
                    window.refresh_live(false);
                }
            }
        }
        WM_DRAWITEM if lparam != 0 => {
            window.draw_button(&*(lparam as *const DRAWITEMSTRUCT));
            return 1;
        }
        FIND_DOCUMENT_READY => {
            window.update_find(hwnd, 0);
            // A new render lays the reader out again: line it up with the source.
            if !window.split_reader_leads.get() {
                window.split_source_y.set(i32::MIN);
                window.split_follow(false);
            }
        }
        READER_MENU => window.reader_menu(hwnd, lparam),
        read_surface::READER_LINK => {
            // A note link opens in Reze; a web or mail link in its app.
            let target = read_surface::CLICKED_LINK.lock().ok().and_then(|mut slot| slot.take());
            if let Some(target) = target {
                if let Some(note) = read_surface::local_note(&target) {
                    window.open(hwnd, note);
                } else if matches!(
                    smd_document::links::classify(&target),
                    smd_document::links::Link::Web(_) | smd_document::links::Link::Mail(_)
                ) {
                    windows_sys::Win32::UI::Shell::ShellExecuteW(
                        hwnd,
                        windows_sys::w!("open"),
                        wide(&target).as_ptr(),
                        null(),
                        null(),
                        windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                    );
                }
            }
        }
        read_surface::READER_INPUT => window.split_reader_leads.set(true),
        read_surface::READER_SCROLLED => {
            if window.split_reader_leads.get() {
                window.split_follow(true);
            }
        }
        read_surface::READER_SOURCE => window.split_click(wparam),
        READER_MEDIA => window.view_media(hwnd, wparam),
        READER_STEP => window.step_action(hwnd, wparam, lparam),
        READER_RUN => window.run_cell(hwnd, wparam),
        crate::live_art::READY => {
            let news = window.live_art.borrow_mut().receive();
            if news && matches!(window.mode.get(), Mode::Live) {
                window.refresh_live(true);
            }
        }
        CELL_DONE if lparam != 0 => {
            let (key, view) = *Box::from_raw(lparam as *mut (u64, crate::python::CellView));
            window.cell_runs.borrow_mut().remove(&key);
            window.cells.borrow_mut().insert(key, view);
            if matches!(window.mode.get(), Mode::Read | Mode::Split) {
                window.render();
            }
        }
        WM_CTLCOLOREDIT
            if lparam as HWND == GetDlgItem(hwnd, FIND_ENTRY as i32)
                || lparam as HWND == GetDlgItem(hwnd, REPLACE_ENTRY as i32) =>
        {
            let colors = window.colors();
            SetTextColor(wparam as HDC, colors.text);
            SetBkColor(wparam as HDC, find_field(&colors));
            return window.find_background.get() as isize;
        }
        WM_COMMAND => match (wparam & 0xffff, wparam >> 16) {
            (FIND, 0) => window.open_find(hwnd),
            // Ctrl+H: find with the replace field ready (Source and Split).
            (REPLACE_OPEN, 0) => {
                window.replace_shown.set(true);
                window.open_find(hwnd);
                // The replace field, once there is something to find.
                if matches!(window.mode.get(), Mode::Source | Mode::Split)
                    && GetWindowTextLengthW(GetDlgItem(hwnd, FIND_ENTRY as i32)) > 0
                {
                    let field = GetDlgItem(hwnd, REPLACE_ENTRY as i32);
                    SetFocus(field);
                    SendMessageW(field, EM_SETSEL, 0, -1);
                }
            }
            (FIND_CLOSE, 0) => window.close_find(hwnd),
            (REPLACE_ONE, 0) => window.replace_found(hwnd, false),
            (REPLACE_ALL, 0) => window.replace_found(hwnd, true),
            (id @ (FIND_CASE | FIND_WORD | FIND_REGEX), 0) => {
                let mut options = window.find_options.get();
                match id {
                    FIND_CASE => options.case = !options.case,
                    FIND_WORD => options.word = !options.word,
                    _ => options.regex = !options.regex,
                }
                window.find_options.set(options);
                window.layout(hwnd);
                InvalidateRect(GetDlgItem(hwnd, id as i32), null(), 0);
                window.update_find(hwnd, 0);
            }
            (FIND_NEXT, 0) => window.update_find(hwnd, 1),
            (FIND_PREVIOUS, 0) => window.update_find(hwnd, -1),
            (FIND_ENTRY | REPLACE_ENTRY, 0x0100 | 0x0200) => {
                // Focus moves the accent outline between the fields.
                let band = window.find_rects.get()[0];
                InvalidateRect(hwnd, &band, 1);
            }
            (REPLACE_TOGGLE, 0) => {
                window.replace_shown.set(!window.replace_shown.get());
                window.layout(hwnd);
                let field = if window.replace_shown.get() { REPLACE_ENTRY } else { FIND_ENTRY };
                SetFocus(GetDlgItem(hwnd, field as i32));
            }
            (FIND_ENTRY, notification) if notification == EN_CHANGE as usize => {
                window.update_find(hwnd, 0)
            }
            (OPEN, 0) => {
                if let Some(path) = choose_file(hwnd, false) {
                    window.open(hwnd, path);
                }
            }
            (SETTINGS, 0) => window.show_settings(hwnd),
            (RECENT | EXPORT_MENU | MORE, 0) => {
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
                    window.session.borrow_mut().theme = Some(if command == DARK {
                        Theme::Dark
                    } else {
                        Theme::Light
                    });
                }
                window.apply_theme(hwnd);
                window.show_mode(hwnd, window.mode.get());
            }
            (SEED, 0) => window.show_settings(hwnd),
            (PDF | THEMED_PDF | OBSIDIAN | PORTABLE, 0) => window.begin_export(hwnd, wparam & 0xffff),
            (SEARCH_FOLDER, 0) => window.search_folder(hwnd),
            (NEW_WINDOW, 0) => {
                // A second Reze window, as GTK's New window: its own process.
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--new-window").spawn();
                }
            }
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
            (VIEW_MEDIA, 0) => window.view_media(hwnd, 0),
            (AGENTS, 0) => window.agents(hwnd),
            (SAVE_AS, 0) => window.save(hwnd, true),
            (action @ (UNDO | REDO), 0) => {
                if window.source_loaded.get()
                    && window.undo_redo(action == UNDO)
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
            (SIDEBAR, 0) => {
                if window.session.borrow().workspace.is_some() {
                    window.sidebar_open.set(!window.sidebar_open.get());
                    window.slide_sidebar(hwnd);
                    window.layout(hwnd);
                } else if let Some(path) = choose_workspace(hwnd) {
                    window.sidebar_open.set(true);
                    window.change_workspace(path);
                    window.layout(hwnd);
                    window.refresh_workspace(hwnd);
                }
            }
            (SHARE, 0) => {
                let menu_anchor = SHARE;
                let mut rect = RECT::default();
                GetWindowRect(GetDlgItem(hwnd, menu_anchor as i32), &mut rect);
                let colors = window.colors();
                let command = menu::show(
                    hwnd,
                    rect,
                    &[
                        menu::Item::new(THEMED_PDF, "Save a shareable PDF…"),
                        menu::Item::new(OBSIDIAN, "Save an Obsidian ZIP…"),
                        menu::Item::new(PORTABLE, "Prepare share copy"),
                    ],
                    menu::Style {
                        background: colors.surface,
                        selected: colors.tabs,
                        ink: colors.text,
                        font: window.font.get(),
                    },
                );
                if command != 0 {
                    window.begin_export(hwnd, command);
                }
            }
            (CENTER_LOCK, 0) => {
                let mut session = window.session.borrow_mut();
                session.center_lock = Some(!session.center_lock.unwrap_or(true));
                drop(session);
                window.apply_zoom();
                InvalidateRect(GetDlgItem(hwnd, CENTER_LOCK as i32), null(), 0);
            }
            (WORKSPACE, 0) => {
                if let Some(path) = choose_workspace(hwnd) {
                    window.sidebar_open.set(true);
                    window.change_workspace(path);
                    window.layout(hwnd);
                    window.refresh_workspace(hwnd);
                }
            }
            (id @ (ZOOM_IN | ZOOM_OUT | ZOOM_RESET), 0) => window.change_zoom(id),
            (FULLSCREEN, 0) => window.toggle_fullscreen(hwnd),
            (MINIMIZE, 0) => {
                ShowWindow(hwnd, SW_MINIMIZE);
            }
            (MAXIMIZE, 0) => {
                ShowWindow(
                    hwnd,
                    if IsZoomed(hwnd) != 0 {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            }
            (CLOSE_WINDOW, 0) => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            (LIVE, 0) => window.show_mode(hwnd, Mode::Live),
            (READ, 0) => window.show_mode(hwnd, Mode::Read),
            (SOURCE, 0) => window.show_mode(hwnd, Mode::Source),
            (SPLIT, 0) => window.show_mode(hwnd, Mode::Split),
            (SAVE, 0) => window.save(hwnd, false),
            (CLOSE_TAB, 0) => window.close_tab(hwnd),
            (NEW_TAB, 0) => window.new_tab(hwnd),
            (NEXT_TAB, 0) => {
                let count = window.inactive.borrow().len() + 1;
                window.select(hwnd, (window.active.get() + 1) % count);
            }
            (EDIT, notification)
                if notification == EN_CHANGE as usize && !window.populating.get() =>
            {
                let mut caret = 0u32;
                SendMessageW(window.source.get(), EM_GETSEL, &mut caret as *mut u32 as usize, 0);
                window.hang_paragraphs(Some(caret as usize));
                // Typed text would take a match's wash; it returns on the next search.
                window.wash_source(&[], None);
                if !window.document.borrow().dirty {
                    window.document.borrow_mut().dirty = true;
                    window.refresh_tabs(hwnd);
                }
                if window.session.borrow().preferences.autosave
                    && window.document.borrow().file.is_some()
                {
                    SetTimer(hwnd, AUTOSAVE_TIMER, 1500, None);
                }
                SetTimer(hwnd, DRAFT_TIMER, 3000, None);
                if window.mode.get() == Mode::Split {
                    KillTimer(hwnd, 1);
                    SetTimer(hwnd, 1, 140, None);
                }
                if matches!(window.mode.get(), Mode::Live | Mode::Source | Mode::Split) {
                    window.live_needs_parse.set(true);
                    KillTimer(hwnd, LIVE_TIMER);
                    SetTimer(hwnd, LIVE_TIMER, 90, None);
                }
            }
            _ => {}
        },
        WM_TIMER if wparam == DRAFT_TIMER => {
            KillTimer(hwnd, DRAFT_TIMER);
            window.settle();
            let _ = window.persist();
        }
        WM_TIMER if wparam == AUTOSAVE_TIMER => {
            KillTimer(hwnd, AUTOSAVE_TIMER);
            let ready = {
                let doc = window.document.borrow();
                doc.dirty && doc.file.is_some()
            };
            if ready && window.session.borrow().preferences.autosave {
                window.save(hwnd, false);
            }
        }
        WM_TIMER if wparam == LIVE_SCROLL_TIMER => {
            KillTimer(hwnd, LIVE_SCROLL_TIMER);
            if !window.live_needs_parse.get() {
                window.refresh_live(false);
            }
        }
        WM_TIMER if wparam == LIVE_TIMER => {
            KillTimer(hwnd, LIVE_TIMER);
            window.live_needs_parse.set(false);
            window.refresh_live(true);
        }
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
                if !extra_window() {
                    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..std::mem::zeroed() };
                    if GetWindowPlacement(hwnd, &mut placement) != 0 && window.fullscreen.get().is_none() {
                        let r = placement.rcNormalPosition;
                        window.session.borrow_mut().window =
                            Some(([r.left, r.top, r.right, r.bottom], IsZoomed(hwnd) != 0));
                    }
                }
                if let Err(error) = window.persist() {
                    message(
                        hwnd,
                        &format!("Could not save the session. {error}"),
                        MB_OK | MB_ICONERROR,
                    );
                }
                // Closed on purpose (allow_close asked about unsaved notes):
                // its drafts are not a crash's to bring back.
                if extra_window() {
                    if let Some(session) = window.session_path.as_deref() {
                        let _ = std::fs::remove_file(crate::window_drafts::path(session, std::process::id()));
                    }
                }
                DestroyWindow(hwnd);
            }
        }
        WM_DESTROY => {
            window.scan_revision.fetch_add(1, Ordering::AcqRel);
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

unsafe fn system_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut light = 1u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    RegGetValueW(
        HKEY_CURRENT_USER,
        windows_sys::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        windows_sys::w!("AppsUseLightTheme"),
        RRF_RT_REG_DWORD,
        null_mut(),
        (&mut light as *mut u32).cast(),
        &mut size,
    ) == 0
        && light == 0
}

/// Accessibility › Interface text size, in percent (Default … Largest).
pub(crate) static INTERFACE_SIZE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

/// Reze's interface font at this window's DPI, shared and kept for the
/// run: dialogs, pickers and bars use it instead of the 8 pt system font.
pub(crate) unsafe fn ui_font(hwnd: HWND) -> HFONT {
    static FONTS: std::sync::Mutex<Vec<(u32, u32, usize)>> = std::sync::Mutex::new(Vec::new());
    let dpi = GetDpiForWindow(hwnd).max(96);
    let percent = INTERFACE_SIZE.load(std::sync::atomic::Ordering::Relaxed);
    let Ok(mut fonts) = FONTS.lock() else { return chrome_font(hwnd) };
    if let Some(&(_, _, font)) = fonts.iter().find(|&&(d, p, _)| d == dpi && p == percent) {
        return font as HFONT;
    }
    let font = chrome_font(hwnd);
    fonts.push((dpi, percent, font as usize));
    font
}

/// Markdown notes under `root`, hidden folders skipped, at most 4000.
fn folder_notes(root: &Path) -> Vec<PathBuf> {
    let mut notes = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
            } else if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "fmd" | "reze" | "smd"))
            {
                notes.push(path);
                if notes.len() >= 4000 {
                    return notes;
                }
            }
        }
    }
    notes.sort();
    notes
}

/// Started from New window: opens empty and leaves the saved tabs alone.
/// Whether process `pid` is still running (a second window's drafts are its own until it ends).
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let running = GetExitCodeProcess(handle, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(handle);
        running
    }
}

fn extra_window() -> bool {
    std::env::args_os().any(|arg| arg == "--new-window")
}

unsafe fn chrome_font(hwnd: HWND) -> HFONT {
    let percent = INTERFACE_SIZE.load(std::sync::atomic::Ordering::Relaxed).clamp(100, 150);
    CreateFontW(
        -((14 * percent * GetDpiForWindow(hwnd).max(96) / 9600) as i32),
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
        // ClearType, natural widths: the system's own UI text.
        CLEARTYPE_NATURAL_QUALITY as u32,
        0,
        wide(crate::fonts::CHROME).as_ptr(),
    )
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font.get());
            DeleteObject(self.find_background.get());
        }
    }
}

/// Reze's folder in Local AppData. Super MD (Reze's former name) used
/// "Super MD Native"; on the first start it is renamed, so settings, tabs
/// and recent notes carry over.
fn data_folder(base: &std::path::Path) -> PathBuf {
    let folder = base.join("Reze");
    let old = base.join("Super MD Native");
    if !folder.exists() && old.is_dir() && std::fs::rename(&old, &folder).is_err() {
        return old;
    }
    folder
}

pub fn run() {
    crate::system::harden_process();
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _ole = (unsafe { OleInitialize(null()) } >= 0).then(|| OleApartment);
    let session_path = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|path| data_folder(&path).join("session.json"));
    let session = Session::read(session_path.as_deref());
    if let Some(folder) = session_path.as_deref().and_then(Path::parent) {
        crate::accents::set_imported(
            std::fs::read_to_string(folder.join("theme.json"))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok()),
        );
    }
    crate::accents::USE_IMPORTED.store(session.preferences.imported_theme, std::sync::atomic::Ordering::Relaxed);
    crate::fonts::load_custom(session.reading_font.as_deref());
    crate::i18n::init(session.preferences.language);
    INTERFACE_SIZE.store(
        [100, 112, 125, 140][usize::from(session.preferences.interface_size.min(3))],
        std::sync::atomic::Ordering::Relaxed,
    );
    if let Ok(mut folder) = crate::session::NEW_NOTE_FOLDER.lock() {
        *folder = session.new_note_folder.clone();
    }
    let sidebar_open = session.workspace.is_some();
    let restored = if session.preferences.restore_tabs {
        session.paths.clone()
    } else {
        Vec::new()
    };
    let active = session
        .active
        .clone()
        .filter(|_| session.preferences.restore_tabs);
    let zoom = session.zoom.unwrap_or(100).clamp(40, 300);
    let _fonts = crate::fonts::Bundled::register();
    let window = Box::new(Window {
        source: Cell::new(null_mut()),
        source_loaded: Cell::new(false),
        disk_notice: Cell::new(false),
        editor_fonts: OnceCell::new(),
        live: RefCell::new(None),
        live_parked: Cell::new(None),
        live_needs_parse: Cell::new(false),
        live_embeds: RefCell::default(),
        live_art: RefCell::default(),
        placing: Cell::new(false),
        bar_seen: Cell::new(None),
        bar_hover: Cell::new(false),
        bar_drag: Cell::new(None),
        bar_line: Cell::new(-1),
        split_reader_leads: Cell::new(false),
        split_busy: Cell::new(false),
        split_source_y: Cell::new(i32::MIN),
        tabs: Cell::new(null_mut()),
        tab_names: RefCell::new(Vec::new()),
        chrome: OnceCell::new(),
        tree: Cell::new(null_mut()),
        scan_revision: Arc::new(AtomicUsize::new(0)),
        scanned_workspace: Arc::new(Mutex::new(None)),
        inactive: RefCell::new(Vec::new()),
        active: Cell::new(0),
        session: RefCell::new(session),
        session_path,
        reader: Cell::new(null_mut()),
        zoom: Cell::new(zoom),
        zoom_drag: Cell::new(false),
        sidebar_open: Cell::new(sidebar_open),
        find_active: Cell::new(false),
        find_index: Cell::new(0),
        find_options: Cell::new(find::Options::default()),
        find_status: RefCell::new(String::new()),
        find_background: Cell::new(null_mut()),
        replace_shown: Cell::new(false),
        find_rects: Cell::new([RECT::default(); 4]),
        fullscreen: Cell::new(None),
        hovered: Cell::new(0),
        study: Cell::new(null_mut()),
        study_shown: Cell::new(false),
        study_slide: Cell::new(None),
        mode_pop: Cell::new(None),
        sidebar_slide: Cell::new(None),
        study_hover: Cell::new(0),
        tooltip: Cell::new(null_mut()),
        buttons: RefCell::new(Vec::new()),
        icons: RefCell::default(),
        mode: Cell::new(Mode::Read),
        document: RefCell::new(Document::default()),
        populating: Cell::new(false),
        font: Cell::new(null_mut()),
        palette: Cell::new(palette_from(accents::roles(
            accents::SYSTEM,
            None,
            None,
            false,
        ))),
        exporting: Cell::new(false),
        cloud: RefCell::new(None),
        bridge: RefCell::new(None),
        cells: RefCell::new(HashMap::new()),
        cell_runs: RefCell::new(HashMap::new()),
        cells_note: RefCell::new(None),
        export_result: Arc::new(Mutex::new(None)),
    });
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = wide("SuperMdNativeWindow");
        let registered = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadImageW(instance, 1 as *const u16, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE) as HICON,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&registered) == 0 {
            return;
        }
        // Four fifths of the work area, centred in it: 1080p at 125% opens
        // roomy and the bottom edge stays above the taskbar.
        let mut work = RECT::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) == 0 {
            work = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
        }
        let (work_width, work_height) = (work.right - work.left, work.bottom - work.top);
        let width = (work_width * 4 / 5).max(1150).min(work_width);
        let height = (work_height * 22 / 25).max(800).min(work_height);
        let mut frame = RECT {
            left: work.left + (work_width - width) / 2,
            top: work.top + (work_height - height) / 2,
            right: work.left + (work_width + width) / 2,
            bottom: work.top + (work_height + height) / 2,
        };
        // First run opens maximized (the system's own maximize, not Reze's
        // fullscreen); after that, as the window was last left, if that
        // place is still on a screen.
        let mut maximized = !extra_window();
        if let Some(([left, top, right, bottom], was_maximized)) = window.session.borrow().window.filter(|_| !extra_window()) {
            let saved = RECT { left, top, right, bottom };
            if right - left >= 480 && bottom - top >= 360
                && !windows_sys::Win32::Graphics::Gdi::MonitorFromRect(&saved, windows_sys::Win32::Graphics::Gdi::MONITOR_DEFAULTTONULL).is_null()
            {
                frame = saved;
            }
            maximized = was_maximized;
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Reze").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            frame.left,
            frame.top,
            frame.right - frame.left,
            frame.bottom - frame.top,
            null_mut(),
            null_mut(),
            instance,
            (window.as_ref() as *const Window).cast(),
        );
        if hwnd.is_null() {
            return;
        }
        // Windows sends the WM_NCCALCSIZE that lets the toolbar row be the
        // title bar only on a frame change; without one, real Windows keeps
        // drawing its own caption above ours (Wine happened not to).
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        // The Reze icon at this monitor's exact title bar and taskbar sizes.
        let dpi = GetDpiForWindow(hwnd).max(96);
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let side = GetSystemMetricsForDpi(metric, dpi);
            let icon = LoadImageW(instance, 1 as *const u16, IMAGE_ICON, side, side, 0);
            if !icon.is_null() {
                SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize);
            }
        }
        window.refresh_tabs(hwnd);
        if !extra_window() {
            for path in restored.into_iter().take(24).filter(|path| path.is_file()) {
                window.open(hwnd, path);
            }
            // Drafts of notes not reopened above come back too, with those
            // of second windows that crashed.
            let mut drafts = std::mem::take(&mut window.session.borrow_mut().drafts);
            let orphans = window
                .session_path
                .as_deref()
                .map(|session| crate::window_drafts::take_orphans(session, process_alive, &mut drafts))
                .unwrap_or_default();
            for key in drafts.keys().filter(|key| !key.starts_with("untitled:")) {
                let path = PathBuf::from(key);
                if path.is_file() && window.document.borrow().path() != Some(path.as_path())
                    && !window.inactive.borrow().iter().any(|doc| doc.path() == Some(path.as_path()))
                {
                    window.open(hwnd, path);
                }
            }
            if let Some(path) = active.filter(|path| path.is_file()) {
                window.open(hwnd, path);
            }
            window.restore_drafts(hwnd, drafts);
            // Safe in the session first, then the windows' files go.
            if !orphans.is_empty() && window.persist().is_ok() {
                orphans.iter().for_each(|file| drop(std::fs::remove_file(file)));
            }
        }
        if let Some(path) = crate::system::launch_file() {
            window.open(hwnd, path);
        }
        ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        window.refresh_workspace(hwnd);
        window.live_agents(hwnd);
        let mut event = MSG::default();
        while GetMessageW(&mut event, null_mut(), 0, 0) > 0 {
            if event.message == WM_MOUSEMOVE && window.fullscreen.get().is_some() {
                window.study_pointer(hwnd);
            }
            if event.message == WM_KEYDOWN
                && (event.wParam == 0x7a || event.wParam == 27 && window.fullscreen.get().is_some())
            {
                if event.lParam & (1 << 30) == 0 {
                    window.toggle_fullscreen(hwnd);
                }
                continue;
            }
            if event.message == WM_KEYDOWN && window.find_active.get() {
                if event.wParam == 27 {
                    window.close_find(hwnd);
                    continue;
                }
                let field = GetDlgItem(hwnd, FIND_ENTRY as i32);
                if event.hwnd == field && event.wParam == 65 && GetKeyState(VK_CONTROL as i32) < 0 {
                    SendMessageW(field, EM_SETSEL, 0, -1);
                    continue;
                }
                if event.wParam == 0x72 || (event.hwnd == field && event.wParam == 13) {
                    let movement = if GetKeyState(VK_SHIFT as i32) < 0 {
                        -1
                    } else {
                        1
                    };
                    window.update_find(hwnd, movement);
                    continue;
                }
            }
            // Alt+W, Alt+R: whole word and regular expression, as VS Code.
            if event.message == WM_SYSKEYDOWN && window.find_active.get() && matches!(event.wParam, 0x57 | 0x52) {
                SendMessageW(hwnd, WM_COMMAND, if event.wParam == 0x57 { FIND_WORD } else { FIND_REGEX }, 0);
                continue;
            }
            if event.message == WM_KEYDOWN && GetKeyState(VK_CONTROL as i32) < 0 {
                let command = match event.wParam {
                    9 => NEXT_TAB,
                    79 => OPEN,
                    70 if GetKeyState(VK_SHIFT as i32) < 0 => SEARCH_FOLDER,
                    70 => FIND,
                    72 => REPLACE_OPEN,
                    78 if GetKeyState(VK_SHIFT as i32) < 0 => NEW_WINDOW,
                    78 => NEW_TAB,
                    80 => COMMANDS,
                    83 => SAVE,
                    87 => CLOSE_TAB,
                    89 => REDO,
                    90 if GetKeyState(VK_SHIFT as i32) < 0 => REDO,
                    90 => UNDO,
                    0xbc => SETTINGS,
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
            if event.message == WM_KEYDOWN
                && event.wParam == 9
                && GetKeyState(VK_CONTROL as i32) >= 0
                && event.hwnd != window.source.get()
            {
                let previous = i32::from(GetKeyState(VK_SHIFT as i32) < 0);
                // Read's page walks its own links and buttons first.
                let reader = window.reader.get();
                if event.hwnd == reader && read_surface::tab(reader, previous == 0) {
                    continue;
                }
                let next = GetNextDlgTabItem(hwnd, GetFocus(), previous);
                if !next.is_null() {
                    SetFocus(next);
                    if next == reader {
                        read_surface::tab(reader, previous == 0);
                    }
                    continue;
                }
            }
            if crate::uia::enter_presses(&event, hwnd) {
                continue;
            }
            if window.edit_key(&event) {
                continue;
            }
            TranslateMessage(&event);
            DispatchMessageW(&event);
        }
        UnregisterClassW(class.as_ptr(), instance);
    }
}

/// Toolbar buttons folded into the ⋮ menu when the window is too narrow
/// for both ends of the toolbar, as GTK's adaptive header: Agents and
/// Share first, then Find.
unsafe fn folded_tools(hwnd: HWND) -> &'static [usize] {
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    let logical = client.right * 96 / GetDpiForWindow(hwnd).max(96) as i32;
    if logical >= 940 {
        &[]
    } else if logical >= 860 {
        &[AGENTS, SHARE]
    } else {
        &[AGENTS, SHARE, FIND]
    }
}
