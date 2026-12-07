use crate::{
    media, picker,
    platform::paint_rtf,
    reader::{self, Reader},
};
use smd_document::{mermaid::Palette, StepDeck};
use std::cell::{Cell, RefCell};
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_LINESCROLL, EM_SETMARGINS};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CONTENT: i32 = 2010;
const PREVIOUS: i32 = 2011;
const NEXT: i32 = 2012;
const ZOOM_OUT: i32 = 2013;
const ZOOM_IN: i32 = 2014;
const EM_SETZOOM: u32 = WM_USER + 225;

struct Presentation {
    deck: StepDeck,
    origin: Option<media::Source>,
    palette: Palette,
    colors: [u32; 3],
    current: Cell<usize>,
    zoom: Cell<usize>,
    worker: RefCell<Option<Reader>>,
}

pub unsafe fn open(
    parent: HWND,
    deck: StepDeck,
    origin: Option<media::Source>,
    palette: Palette,
    colors: [u32; 3],
) {
    let presentation = Presentation {
        deck,
        origin,
        palette,
        colors,
        current: Cell::new(0),
        zoom: Cell::new(100),
        worker: RefCell::new(None),
    };
    picker::dialog(
        parent,
        if presentation.deck.title.is_empty() {
            "Present steps"
        } else {
            &presentation.deck.title
        },
        (440, 280),
        WS_THICKFRAME | WS_MAXIMIZEBOX,
        Some(window_proc),
        (&presentation as *const Presentation) as isize,
    );
}

impl Presentation {
    unsafe fn display(&self, hwnd: HWND) {
        let current = self.current.get();
        let step = &self.deck.steps[current];
        let title = format!(
            "{} · {} of {}",
            step.label,
            current + 1,
            self.deck.steps.len()
        );
        SetWindowTextW(hwnd, wide(&title).as_ptr());
        let content = GetDlgItem(hwnd, CONTENT);
        let first_line = SendMessageW(content, EM_GETFIRSTVISIBLELINE, 0, 0);
        SendMessageW(content, EM_LINESCROLL, 0, -first_line);
        if let Some(worker) = self.worker.borrow().as_ref() {
            let intro = if current == 0 {
                self.deck.intro.as_str()
            } else {
                ""
            };
            let markdown = format!(
                "# {}\n\n{intro}\n\n{}",
                step.label.replace('\n', " "),
                step.body
            );
            worker.request(reader::Preview {
                source: markdown,
                text: self.colors[1],
                accent: self.colors[2],
                origin: self.origin.clone(),
                palette: self.palette.clone(),
                initial: true,
            });
        }
        EnableWindow(GetDlgItem(hwnd, PREVIOUS), (current > 0) as i32);
        EnableWindow(
            GetDlgItem(hwnd, NEXT),
            (current + 1 < self.deck.steps.len()) as i32,
        );
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn layout(hwnd: HWND) {
    let mut rect = Default::default();
    GetClientRect(hwnd, &mut rect);
    let y = (rect.bottom - 38).max(0);
    MoveWindow(GetDlgItem(hwnd, CONTENT), 0, 0, rect.right, y, 1);
    for (index, id) in [PREVIOUS, NEXT, ZOOM_OUT, ZOOM_IN, IDCANCEL]
        .into_iter()
        .enumerate()
    {
        MoveWindow(
            GetDlgItem(hwnd, id),
            12 + index as i32 * 100,
            y + 6,
            92,
            26,
            1,
        );
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if msg == WM_INITDIALOG {
        let state = &*(lparam as *const Presentation);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam);
        let instance = GetModuleHandleW(null());
        for (id, class, label, style) in [
            (
                CONTENT,
                "RICHEDIT50W",
                "",
                WS_VSCROLL | (ES_READONLY | ES_MULTILINE) as u32,
            ),
            (PREVIOUS, "BUTTON", "Previous", 0),
            (NEXT, "BUTTON", "Next", BS_DEFPUSHBUTTON as u32),
            (ZOOM_OUT, "BUTTON", "Zoom out", 0),
            (ZOOM_IN, "BUTTON", "Zoom in", 0),
            (IDCANCEL, "BUTTON", "Close", 0),
        ] {
            let control = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | WS_TABSTOP | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                hwnd,
                id as HMENU,
                instance,
                null(),
            );
            if control.is_null() {
                EndDialog(hwnd, 0);
                return 1;
            }
            SendMessageW(
                control,
                WM_SETFONT,
                GetStockObject(DEFAULT_GUI_FONT) as usize,
                1,
            );
        }
        let content = GetDlgItem(hwnd, CONTENT);
        SendMessageW(content, WM_USER + 67, 0, state.colors[0] as isize);
        SendMessageW(content, EM_SETMARGINS, 3, (32 << 16) | 32);
        state.worker.replace(Some(Reader::new(hwnd as usize)));
        SendMessageW(hwnd, DM_SETDEFID, NEXT as usize, 0);
        ShowWindow(hwnd, SW_MAXIMIZE);
        layout(hwnd);
        state.display(hwnd);
        return 1;
    }
    let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Presentation).as_ref()
    else {
        return 0;
    };
    let action = (wparam & 0xffff) as i32;
    match (msg, action) {
        (WM_SIZE, _) => layout(hwnd),
        (WM_CLOSE, _) | (WM_COMMAND, IDCANCEL) => {
            EndDialog(hwnd, 0);
        }
        (WM_DESTROY, _) => {
            state.worker.replace(None);
        }
        (WM_COMMAND, PREVIOUS | NEXT) => {
            let current = state.current.get();
            let next = if action == PREVIOUS {
                current.saturating_sub(1)
            } else {
                (current + 1).min(state.deck.steps.len() - 1)
            };
            if next != current {
                state.current.set(next);
                state.display(hwnd);
            }
        }
        (WM_COMMAND, ZOOM_IN | ZOOM_OUT) => {
            let zoom = state.zoom.get();
            let zoom = if action == ZOOM_IN {
                (zoom + 25).min(400)
            } else {
                (zoom - 25).max(50)
            };
            state.zoom.set(zoom);
            SendMessageW(GetDlgItem(hwnd, CONTENT), EM_SETZOOM, zoom, 100);
        }
        (reader::READY, _) => {
            if let Some(formatted) = state.worker.borrow().as_ref().and_then(Reader::take) {
                paint_rtf(GetDlgItem(hwnd, CONTENT), &formatted);
            }
        }
        _ => return 0,
    }
    1
}
