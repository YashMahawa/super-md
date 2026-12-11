use crate::{chrome::Canvas, media, picker, read_surface, reader};
use smd_document::{mermaid::Palette, StepDeck};
use std::cell::Cell;
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CONTENT: i32 = 2010;
const VIEWER_TITLE: i32 = 2015;
const PREVIOUS: i32 = 2011;
const NEXT: i32 = 2012;
const ZOOM_OUT: i32 = 2013;
const ZOOM_IN: i32 = 2014;
const FIT: i32 = 2016;
const COPY: i32 = 2017;
const SAVE: i32 = 2018;
const NAVIGATION: [i32; 5] = [PREVIOUS, NEXT, ZOOM_OUT, ZOOM_IN, IDCANCEL];
/// The media viewer's bar, as GTK's diagram viewer: zoom out, fit, zoom in,
/// copy, save a copy, then the deck's previous/next and close.
const VIEWER: [i32; 8] = [PREVIOUS, NEXT, ZOOM_OUT, FIT, ZOOM_IN, COPY, SAVE, IDCANCEL];

fn buttons(state: &Presentation) -> &'static [i32] {
    if state.media_only { &VIEWER } else { &NAVIGATION }
}

/// Button width in 96-DPI pixels: symbols are square, words are wider.
fn button_width(id: i32) -> i32 {
    match id {
        FIT | COPY | SAVE => 62,
        _ => 42,
    }
}
const UPDATE_BAR: usize = 1;

struct Presentation {
    deck: StepDeck,
    origin: Option<media::Source>,
    palette: Palette,
    colors: [u32; 3],
    current: Cell<usize>,
    zoom: Cell<usize>,
    media_only: bool,
    bar_visible: Cell<bool>,
    chrome: Option<Canvas>,
    label: std::cell::RefCell<String>,
    bar_background: HBRUSH,
}

impl Drop for Presentation {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.bar_background);
        }
    }
}

pub unsafe fn open(
    parent: HWND,
    deck: StepDeck,
    origin: Option<media::Source>,
    palette: Palette,
    colors: [u32; 3],
) {
    open_at(parent, deck, origin, palette, colors, 0, false);
}

pub unsafe fn open_at(
    parent: HWND,
    deck: StepDeck,
    origin: Option<media::Source>,
    palette: Palette,
    colors: [u32; 3],
    index: usize,
    media_only: bool,
) {
    if deck.steps.is_empty() {
        return;
    }
    let current = index.min(deck.steps.len() - 1);
    let presentation = Presentation {
        deck,
        origin,
        palette,
        colors,
        current: Cell::new(current),
        zoom: Cell::new(100),
        media_only,
        bar_visible: Cell::new(true),
        chrome: Canvas::new().ok(),
        label: std::cell::RefCell::new(String::new()),
        bar_background: CreateSolidBrush(colors[0]),
    };
    picker::dialog(
        parent,
        if presentation.deck.title.is_empty() {
            "Present steps"
        } else {
            &presentation.deck.title
        },
        (440, 280),
        0,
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
        if self.media_only {
            SetWindowTextW(GetDlgItem(hwnd, VIEWER_TITLE), wide(&title).as_ptr());
        }
        self.label.replace(title);
        InvalidateRect(hwnd, null(), 0);
        let content = GetDlgItem(hwnd, CONTENT);
        let intro = if current == 0 {
            self.deck.intro.as_str()
        } else {
            ""
        };
        let markdown = if self.media_only {
            step.body.clone()
        } else {
            format!(
                "# {}\n\n{intro}\n\n{}",
                step.label.replace('\n', " "),
                step.body
            )
        };
        read_surface::clear(content);
        if !self.media_only && self.zoom.get() == 100 {
            read_surface::fit(content);
        }
        read_surface::request(
            content,
            reader::Preview {
                source: reader::Source::Edited(markdown),
                text: self.colors[1],
                origin: self.origin.clone(),
                palette: self.palette.clone(),
                step_positions: Default::default(),
                cells: Default::default(),
            },
            read_surface::Anchor::default(),
        );
        EnableWindow(GetDlgItem(hwnd, PREVIOUS), (current > 0) as i32);
        EnableWindow(
            GetDlgItem(hwnd, NEXT),
            (current + 1 < self.deck.steps.len()) as i32,
        );
    }
}

/// The picture the viewer shows: the one at the centre of its page.
unsafe fn picture(hwnd: HWND) -> Option<(Vec<u8>, Option<String>)> {
    let content = GetDlgItem(hwnd, CONTENT);
    let mut rect = RECT::default();
    GetWindowRect(content, &mut rect);
    let centre = POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
    read_surface::copyables(content, centre).into_iter().find_map(|copyable| match copyable {
        read_surface::Copyable::Image { png, svg } => Some((png, svg)),
        _ => None,
    })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn scale(hwnd: HWND, value: i32) -> i32 {
    value * GetDpiForWindow(hwnd).max(96) as i32 / 96
}

unsafe fn layout(hwnd: HWND, state: &Presentation) {
    let mut rect = RECT::default();
    GetClientRect(hwnd, &mut rect);
    let bar_height = if state.bar_visible.get() {
        scale(hwnd, 54)
    } else {
        0
    };
    let content_top = if state.media_only { 0 } else { bar_height };
    MoveWindow(
        GetDlgItem(hwnd, CONTENT),
        0,
        content_top,
        rect.right,
        (rect.bottom - content_top).max(0),
        1,
    );
    let row: i32 = buttons(state).iter().map(|&id| button_width(id) + 4).sum::<i32>() + 12;
    if state.media_only {
        // The title stops short of the buttons, so it never paints over them.
        let title = GetDlgItem(hwnd, VIEWER_TITLE);
        SetWindowPos(
            title,
            HWND_TOP,
            scale(hwnd, 24),
            0,
            (rect.right - scale(hwnd, row + 24)).max(0),
            bar_height,
            SWP_NOACTIVATE,
        );
        ShowWindow(
            title,
            if state.bar_visible.get() {
                SW_SHOWNA
            } else {
                SW_HIDE
            },
        );
    }
    let mut left = rect.right - scale(hwnd, row);
    for &id in buttons(state) {
        let button = GetDlgItem(hwnd, id);
        MoveWindow(
            button,
            left,
            scale(hwnd, 8),
            scale(hwnd, button_width(id)),
            scale(hwnd, 38),
            1,
        );
        left += scale(hwnd, button_width(id) + 4);
        SetWindowPos(
            button,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
        );
        ShowWindow(
            button,
            if state.bar_visible.get() {
                SW_SHOWNA
            } else {
                SW_HIDE
            },
        );
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe extern "system" fn content_proc(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(content_proc), id);
    }
    if message == WM_MOUSEWHEEL && (w & 0x0008) != 0 {
        // Ctrl+wheel zooms, as in GTK's viewer and the main reader.
        let delta = (w >> 16) as i16;
        let command = if delta > 0 { ZOOM_IN } else { ZOOM_OUT };
        PostMessageW(GetParent(hwnd), WM_COMMAND, command as usize, 0);
        return 0;
    }
    if message == WM_KEYDOWN {
        let control = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0;
        let command = match w {
            0x43 if control => COPY,
            0x53 if control => SAVE,
            0x30 | 0x60 => FIT,
            0x1b => IDCANCEL,
            0x25 | 0x21 => PREVIOUS,
            0x27 | 0x22 => NEXT,
            0xbb | 0x6b => ZOOM_IN,
            0xbd | 0x6d => ZOOM_OUT,
            _ => 0,
        };
        if command != 0 {
            PostMessageW(GetParent(hwnd), WM_COMMAND, command as usize, 0);
            return 0;
        }
    }
    DefSubclassProc(hwnd, message, w, l)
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
        let content = read_surface::create(
            hwnd,
            CONTENT,
            read_surface::Colors {
                background: state.colors[0],
                text: state.colors[1],
                surface: state.colors[0],
                accent: state.colors[2],
                outline: state.colors[1],
                muted: state.colors[1],
                on_accent: read_surface::readable_on(state.colors[2]),
                callout_surface: state.colors[0],
                backdrop: crate::accents::Backdrop::Plain,
            },
        );
        if content.is_null() {
            EndDialog(hwnd, 0);
            return 1;
        }
        ShowWindow(content, SW_SHOW);
        if state.media_only {
            read_surface::center_media(content);
            let title = CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                null(),
                WS_CHILD | 0x0200, // SS_CENTERIMAGE
                0,
                0,
                0,
                0,
                hwnd,
                VIEWER_TITLE as HMENU,
                instance,
                null(),
            );
            SendMessageW(
                title,
                WM_SETFONT,
                crate::platform::ui_font(hwnd) as usize,
                1,
            );
        }
        SetWindowSubclass(content, Some(content_proc), 1, 0);
        for (id, label) in [
            (PREVIOUS, "Previous"),
            (NEXT, "Next"),
            (ZOOM_OUT, "Zoom out (−)"),
            (FIT, "Fit to window (0)"),
            (ZOOM_IN, "Zoom in (+)"),
            (COPY, "Copy picture (Ctrl+C)"),
            (SAVE, "Save a copy (Ctrl+S)"),
            (IDCANCEL, "Close (Esc)"),
        ] {
            if !buttons(state).contains(&id) {
                continue;
            }
            let control = CreateWindowExW(
                0,
                windows_sys::w!("BUTTON"),
                wide(label).as_ptr(),
                WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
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
                crate::platform::ui_font(hwnd) as usize,
                1,
            );
        }
        let owner = GetWindow(hwnd, GW_OWNER);
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            let bounds = info.rcMonitor;
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            SetWindowLongW(hwnd, GWL_STYLE, (style & !(WS_CAPTION | WS_SYSMENU)) as i32);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_FRAMECHANGED | SWP_NOZORDER,
            );
        }
        if state.media_only {
            SetTimer(hwnd, UPDATE_BAR, 120, None);
        }
        layout(hwnd, state);
        state.display(hwnd);
        SetFocus(content);
        return 0;
    }
    let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Presentation).as_ref()
    else {
        return 0;
    };
    let action = (wparam & 0xffff) as i32;
    match (msg, action) {
        (WM_ACTIVATE | WM_SETTINGCHANGE, _) => {
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(GetDlgItem(hwnd, CONTENT), null(), 0);
            return 0;
        }
        (WM_SIZE, _) => layout(hwnd, state),
        (WM_TIMER, _) if wparam == UPDATE_BAR => {
            let mut cursor = POINT::default();
            GetCursorPos(&mut cursor);
            ScreenToClient(hwnd, &mut cursor);
            let show = (0..scale(hwnd, 72)).contains(&cursor.y);
            if state.bar_visible.replace(show) != show {
                layout(hwnd, state);
                if !show {
                    SetFocus(GetDlgItem(hwnd, CONTENT));
                }
            }
        }
        (WM_CTLCOLORSTATIC, _) if lparam as HWND == GetDlgItem(hwnd, VIEWER_TITLE) => {
            SetBkColor(wparam as HDC, state.colors[0]);
            SetTextColor(wparam as HDC, state.colors[1]);
            return state.bar_background as isize;
        }
        (WM_ERASEBKGND, _) => return 1,
        (WM_PAINT, _) => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut area = RECT::default();
            GetClientRect(hwnd, &mut area);
            area.bottom = scale(hwnd, 54);
            let brush = CreateSolidBrush(state.colors[0]);
            FillRect(dc, &area, brush);
            DeleteObject(brush);
            area.left += scale(hwnd, 24);
            area.right -= scale(hwnd, 246);
            let title = wide(&state.label.borrow());
            let old = SelectObject(dc, crate::platform::ui_font(hwnd));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, state.colors[1]);
            DrawTextW(
                dc,
                title.as_ptr(),
                -1,
                &mut area,
                DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            EndPaint(hwnd, &paint);
        }
        (WM_DRAWITEM, _) if lparam != 0 => {
            let item = &*(lparam as *const DRAWITEMSTRUCT);
            let label = match item.CtlID as i32 {
                PREVIOUS => "‹",
                NEXT => "›",
                ZOOM_OUT => "−",
                ZOOM_IN => "+",
                FIT => "Fit",
                COPY => "Copy",
                SAVE => "Save",
                IDCANCEL => "×",
                _ => return 0,
            };
            if let Some(canvas) = &state.chrome {
                let fill = state.colors[0];
                let active = item.itemState & ODS_DISABLED == 0;
                let ink = if active {
                    state.colors[1]
                } else {
                    mix(fill, state.colors[1], 0.4)
                };
                let _ = canvas.paint(item.hDC, item.rcItem, fill, |canvas| {
                    canvas.pill(
                        item.rcItem,
                        mix(fill, state.colors[2], 0.20),
                        (item.itemState & ODS_FOCUS != 0).then_some(ink),
                    );
                });
                let old = SelectObject(item.hDC, crate::platform::ui_font(item.hwndItem));
                let mut rect = item.rcItem;
                SetBkMode(item.hDC, TRANSPARENT as i32);
                SetTextColor(item.hDC, ink);
                DrawTextW(
                    item.hDC,
                    wide(label).as_ptr(),
                    -1,
                    &mut rect,
                    DT_VCENTER | DT_SINGLELINE | DT_CENTER | DT_NOPREFIX,
                );
                SelectObject(item.hDC, old);
            }
            return 1;
        }
        // Enter presses the focused bar button, as Space does.
        (WM_COMMAND, IDOK) => {
            crate::uia::press(windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus());
        }
        (WM_CLOSE, _) | (WM_COMMAND, IDCANCEL) => {
            KillTimer(hwnd, UPDATE_BAR);
            EndDialog(hwnd, 0);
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
        (WM_COMMAND, FIT) => {
            state.zoom.set(100);
            read_surface::zoom(GetDlgItem(hwnd, CONTENT), 100, true);
        }
        (WM_COMMAND, COPY | SAVE) => {
            let Some((png, svg)) = picture(hwnd) else {
                return 1;
            };
            if action == COPY {
                crate::clipboard::write_image(hwnd, &png, svg.as_deref());
            } else {
                let (filter, suffix) = if svg.is_some() {
                    ("SVG image\0*.svg\0\0", "svg")
                } else {
                    ("PNG image\0*.png\0\0", "png")
                };
                if let Some(path) = crate::platform::file_dialog(hwnd, true, filter, suffix) {
                    let bytes = svg.map_or(png, String::into_bytes);
                    if std::fs::write(&path, bytes).is_err() {
                        crate::notice::tell(hwnd, crate::i18n::tr("Could not save the picture."));
                    }
                }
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
            // A zoomed picture pans sideways (wheel with Shift, arrow keys);
            // Fit centres it again.
            read_surface::zoom(GetDlgItem(hwnd, CONTENT), zoom, zoom <= 100);
        }
        _ => return 0,
    }
    1
}

fn mix(a: u32, b: u32, amount: f32) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|shift| {
            let from = ((a >> shift) & 255) as f32;
            let to = ((b >> shift) & 255) as f32;
            ((from + (to - from) * amount).round() as u32) << shift
        })
        .fold(0, |rgb, channel| rgb | channel)
}
