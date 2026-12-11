use crate::{chrome::Canvas, workspace::Entry};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashSet,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::*,
    },
};

#[path = "sidebar_access.rs"]
mod a11y;

const CLASS: *const u16 = windows_sys::w!("SuperMD.Workspace");

#[derive(Clone, Copy)]
pub struct Colors {
    pub background: u32,
    pub surface: u32,
    pub text: u32,
    pub accent: u32,
    pub secondary: u32,
    pub on_secondary: u32,
    /// Folder chevrons, as GTK paints folder icons.
    pub tertiary: u32,
}

struct Row {
    path: PathBuf,
    depth: i32,
    end: usize,
    folder: bool,
}

struct Drawer {
    colors: Colors,
    font: HFONT,
    canvas: OnceCell<Option<Canvas>>,
    rows: Vec<Row>,
    open: HashSet<usize>,
    visible: Vec<usize>,
    offset: usize,
    selected: usize,
    hover: Option<usize>,
    /// Rows drawn cut short: position, full name and where it sits, so
    /// the tooltip shows only for names that do not fit, as GTK's.
    truncated: std::cell::RefCell<Vec<(usize, Vec<u16>, RECT)>>,
    tip: HWND,
}

impl Drawer {
    fn install(&mut self, root: Entry) {
        fn append(rows: &mut Vec<Row>, entry: Entry, depth: i32) {
            let start = rows.len();
            rows.push(Row {
                path: entry.path,
                depth,
                end: start + 1,
                folder: depth == 0 || !entry.children.is_empty(),
            });
            for child in entry.children {
                append(rows, child, depth + 1);
            }
            rows[start].end = rows.len();
        }
        self.rows.clear();
        append(&mut self.rows, root, 0);
        self.open = HashSet::from([0]);
        self.offset = 0;
        self.selected = 0;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.visible.clear();
        let mut index = 0;
        while index < self.rows.len() {
            self.visible.push(index);
            index = if self.open.contains(&index) {
                index + 1
            } else {
                self.rows[index].end
            };
        }
        self.selected = self.selected.min(self.visible.len().saturating_sub(1));
        self.offset = self.offset.min(self.selected);
        self.hover = None;
    }

    fn select(&mut self, position: usize, page: usize) {
        self.selected = position.min(self.visible.len().saturating_sub(1));
        self.offset = self.offset.clamp(
            self.selected.saturating_sub(page.saturating_sub(1)),
            self.selected,
        );
    }

    unsafe fn activate(&mut self, hwnd: HWND) {
        let Some(&index) = self.visible.get(self.selected) else {
            return;
        };
        if self.rows[index].folder {
            if !self.open.remove(&index) {
                self.open.insert(index);
            }
            self.rebuild();
        } else {
            PostMessageW(GetParent(hwnd), crate::platform::WORKSPACE_OPEN, index, 0);
        }
    }
}

pub unsafe fn create(
    parent: HWND,
    instance: HINSTANCE,
    id: usize,
    colors: Colors,
    font: HFONT,
) -> HWND {
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: CLASS,
        style: CS_DBLCLKS,
        ..Default::default()
    });
    let data = (colors, font);
    let hwnd = CreateWindowExW(
        0,
        CLASS,
        windows_sys::w!("Workspace folders"),
        WS_CHILD | WS_TABSTOP,
        0,
        0,
        0,
        0,
        parent,
        id as HMENU,
        instance,
        (&data as *const (Colors, HFONT)).cast(),
    );
    a11y::attach(hwnd);
    hwnd
}

pub unsafe fn install(hwnd: HWND, root: Entry) {
    if let Some(model) = state(hwnd) {
        model.borrow_mut().install(root);
    }
    InvalidateRect(hwnd, null(), 0);
}

pub unsafe fn theme(hwnd: HWND, colors: Colors, font: HFONT) {
    if let Some(model) = state(hwnd) {
        let mut model = model.borrow_mut();
        model.colors = colors;
        model.font = font;
    }
    InvalidateRect(hwnd, null(), 0);
}

pub unsafe fn path(hwnd: HWND, row: usize) -> Option<PathBuf> {
    state(hwnd)?
        .borrow()
        .rows
        .get(row)
        .map(|row| row.path.clone())
}

pub unsafe fn notes(hwnd: HWND) -> Vec<PathBuf> {
    state(hwnd).map_or_else(Vec::new, |state| {
        state
            .borrow()
            .rows
            .iter()
            .filter(|row| !row.folder)
            .map(|row| row.path.clone())
            .collect()
    })
}

/// Where a visible row is drawn, `offset` rows scrolled away.
fn row_rect(area: RECT, row_height: i32, position: usize, offset: usize) -> RECT {
    let top = (position as i32 - offset as i32) * row_height;
    RECT {
        left: 1,
        top,
        right: area.right - 1,
        bottom: top + row_height - 2,
    }
}

unsafe fn state(hwnd: HWND) -> Option<&'static RefCell<Drawer>> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Drawer>).as_ref()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_CREATE {
        let init = &*(l as *const CREATESTRUCTW);
        let (colors, font) = *(init.lpCreateParams as *const (Colors, HFONT));
        let drawer = Drawer {
            colors,
            font,
            canvas: OnceCell::new(),
            rows: Vec::new(),
            open: HashSet::new(),
            visible: Vec::new(),
            offset: 0,
            selected: 0,
            hover: None,
            truncated: Default::default(),
            tip: null_mut(),
        };
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            Box::into_raw(Box::new(RefCell::new(drawer))) as isize,
        );
        return 0;
    }
    if msg == WM_NCDESTROY {
        let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<Drawer>;
        if !ptr.is_null() {
            drop(Box::from_raw(ptr));
        }
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let Some(model) = state(hwnd) else {
        return DefWindowProcW(hwnd, msg, w, l);
    };
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let mut area = RECT::default();
    GetClientRect(hwnd, &mut area);
    let row_height = 36 * dpi / 96;
    let page = (area.bottom / row_height).max(1) as usize;
    let row_rect = |position: usize, offset: usize| row_rect(area, row_height, position, offset);
    match msg {
        WM_ERASEBKGND => return 1,
        WM_GETDLGCODE => return DLGC_WANTARROWS as isize,
        WM_PAINT => {
            let model = model.borrow();
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let end = (model.offset + page + 1).min(model.visible.len());
            model.truncated.borrow_mut().clear();
            let focus = GetFocus() == hwnd;
            let painted = model
                .canvas
                .get_or_init(|| Canvas::new().ok())
                .as_ref()
                .is_some_and(|canvas| {
                    canvas
                        .paint(dc, area, model.colors.background, |canvas| {
                            for position in model.offset..end {
                                if position == model.selected || Some(position) == model.hover {
                                    canvas.pill(
                                        row_rect(position, model.offset),
                                        if position == model.selected {
                                            model.colors.secondary
                                        } else {
                                            model.colors.surface
                                        },
                                        (focus && position == model.selected)
                                            .then_some(model.colors.accent),
                                    );
                                }
                            }
                        })
                        .is_ok()
                });
            if !painted {
                let brush = CreateSolidBrush(model.colors.background);
                FillRect(dc, &area, brush);
                DeleteObject(brush);
            }
            let font = SelectObject(dc, model.font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, model.colors.text);
            for position in model.offset..end {
                let index = model.visible[position];
                let row = &model.rows[index];
                let mut rect = row_rect(position, model.offset);
                rect.left = (12 + row.depth.min(6) * 12) * dpi / 96;
                rect.right -= 6 * dpi / 96;
                let name = row
                    .path
                    .file_name()
                    .unwrap_or(row.path.as_os_str())
                    .to_string_lossy();
                let prefix = if !row.folder {
                    "  "
                } else if model.open.contains(&index) {
                    "˅  "
                } else {
                    "›  "
                };
                let ink = if position == model.selected {
                    model.colors.on_secondary
                } else {
                    model.colors.text
                };
                let prefix: Vec<u16> = prefix.encode_utf16().collect();
                let mut size = SIZE::default();
                GetTextExtentPoint32W(dc, prefix.as_ptr(), prefix.len() as i32, &mut size);
                SetTextColor(
                    dc,
                    if row.folder && position != model.selected {
                        model.colors.tertiary
                    } else {
                        ink
                    },
                );
                DrawTextW(
                    dc,
                    prefix.as_ptr(),
                    prefix.len() as i32,
                    &mut rect.clone(),
                    DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                rect.left += size.cx;
                let units: Vec<u16> = name.encode_utf16().collect();
                let mut extent = SIZE::default();
                GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut extent);
                if extent.cx > rect.right - rect.left {
                    model
                        .truncated
                        .borrow_mut()
                        .push((position, units.clone(), rect));
                }
                SetTextColor(dc, ink);
                DrawTextW(
                    dc,
                    units.as_ptr(),
                    units.len() as i32,
                    &mut rect,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            SelectObject(dc, font);
            EndPaint(hwnd, &paint);
            return 0;
        }
        WM_MOUSEWHEEL => {
            let mut model = model.borrow_mut();
            let delta = -((w >> 16) as i16 as i32) / 40;
            model.offset = model
                .offset
                .saturating_add_signed(delta as isize)
                .min(model.visible.len().saturating_sub(page));
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            if msg != WM_MOUSEMOVE {
                SetFocus(hwnd);
            }
            let mut model = model.borrow_mut();
            let position = model.offset + (((l >> 16) as i16 as i32).max(0) / row_height) as usize;
            if msg == WM_MOUSEMOVE {
                let hit = (position < model.visible.len()).then_some(position);
                if model.hover == hit {
                    return 0;
                }
                model.hover = hit;
                show_full_name(hwnd, &mut model, hit);
            } else if position < model.visible.len() {
                model.select(position, page);
                let index = model.visible[position];
                if msg == WM_LBUTTONDBLCLK || model.rows[index].folder {
                    // A folder switches on the first click.
                    if msg != WM_LBUTTONDBLCLK || !model.rows[index].folder {
                        model.activate(hwnd);
                    }
                }
            }
        }
        WM_KEYDOWN if matches!(w, 0x25 | 0x27) => {
            // Left and Right open, close and climb folders, as tree views.
            let mut model = model.borrow_mut();
            let rows: Vec<(i32, bool, bool)> = model
                .visible
                .iter()
                .map(|&index| (model.rows[index].depth, model.rows[index].folder, model.open.contains(&index)))
                .collect();
            let selected = model.selected;
            match crate::access::tree_arrow(&rows, selected, w == 0x27) {
                crate::access::TreeStep::Expand | crate::access::TreeStep::Collapse => model.activate(hwnd),
                crate::access::TreeStep::Move(position) => model.select(position, page),
                crate::access::TreeStep::Stay => {}
            }
        }
        WM_KEYDOWN if matches!(w, 0x0d | 0x20 | 0x24 | 0x23 | 0x26 | 0x28) => {
            let mut model = model.borrow_mut();
            let position = match w {
                0x0d | 0x20 => {
                    model.activate(hwnd);
                    model.selected
                }
                0x24 => 0,
                0x23 => model.visible.len().saturating_sub(1),
                0x26 => model.selected.saturating_sub(1),
                _ => model.selected + 1,
            };
            model.select(position, page);
        }
        WM_SETFOCUS | WM_KILLFOCUS | WM_SIZE => {}
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    InvalidateRect(hwnd, null(), 0);
    0
}

/// A tooltip with the full name, only over a name drawn cut short.
unsafe fn show_full_name(hwnd: HWND, model: &mut Drawer, hover: Option<usize>) {
    use windows_sys::Win32::UI::Controls::*;
    let mut tip = model.tip;
    if tip.is_null() {
        tip = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            null(),
            WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
            0,
            0,
            0,
            0,
            hwnd,
            null_mut(),
            null_mut(),
            null(),
        );
        if tip.is_null() {
            return;
        }
        let mut tool = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            hwnd,
            ..Default::default()
        };
        SendMessageW(
            tip,
            TTM_ADDTOOLW,
            0,
            (&mut tool as *mut TTTOOLINFOW) as isize,
        );
        SendMessageW(tip, WM_SETFONT, model.font as usize, 0);
        model.tip = tip;
    }
    let mut tool = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd,
        ..Default::default()
    };
    let found = hover.and_then(|position| {
        model
            .truncated
            .borrow()
            .iter()
            .find(|(row, _, _)| *row == position)
            .map(|(_, name, rect)| (name.clone(), *rect))
    });
    let Some((mut name, rect)) = found else {
        SendMessageW(
            tip,
            TTM_TRACKACTIVATE,
            0,
            (&mut tool as *mut TTTOOLINFOW) as isize,
        );
        return;
    };
    name.push(0);
    tool.lpszText = name.as_mut_ptr();
    SendMessageW(
        tip,
        TTM_UPDATETIPTEXTW,
        0,
        (&mut tool as *mut TTTOOLINFOW) as isize,
    );
    let mut point = POINT {
        x: rect.left,
        y: rect.bottom,
    };
    ClientToScreen(hwnd, &mut point);
    SendMessageW(
        tip,
        TTM_TRACKPOSITION,
        0,
        ((point.y as isize & 0xffff) << 16) | (point.x as isize & 0xffff),
    );
    SendMessageW(
        tip,
        TTM_TRACKACTIVATE,
        1,
        (&mut tool as *mut TTTOOLINFOW) as isize,
    );
}
