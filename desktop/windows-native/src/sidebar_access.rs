//! The workspace tree as UI Automation sees it: a tree of folders and
//! notes, from the rows and row rectangles the drawer paints.

use super::*;
use crate::access::{self, Action, Rect, TreeRow};
use crate::uia;

pub(super) unsafe fn attach(hwnd: HWND) {
    uia::attach(hwnd, |hwnd| describe(hwnd), |hwnd, key, action| act(hwnd, key, action));
}

unsafe fn geometry(hwnd: HWND) -> (RECT, i32, usize) {
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let mut area = RECT::default();
    GetClientRect(hwnd, &mut area);
    let row_height = 36 * dpi / 96;
    (area, row_height, (area.bottom / row_height).max(1) as usize)
}

unsafe fn describe(hwnd: HWND) -> Option<access::Model> {
    let model = state(hwnd)?.try_borrow().ok()?;
    let (area, row_height, page) = geometry(hwnd);
    let names: Vec<String> = model
        .visible
        .iter()
        .map(|&index| {
            let path = &model.rows[index].path;
            path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
        })
        .collect();
    let rows: Vec<(usize, TreeRow)> = model
        .visible
        .iter()
        .zip(&names)
        .map(|(&index, name)| {
            let row = &model.rows[index];
            (index, TreeRow { name, depth: row.depth, folder: row.folder, open: model.open.contains(&index) })
        })
        .collect();
    let shown = model.offset..(model.offset + page + 1).min(model.visible.len());
    Some(access::tree(
        crate::i18n::tr("Workspace folders"),
        &rows,
        model.selected,
        GetFocus() == hwnd,
        |position| {
            shown.contains(&position).then(|| {
                let row = row_rect(area, row_height, position, model.offset);
                Rect::new(row.left, row.top, row.right, row.bottom.min(area.bottom))
            })
        },
    ))
}

unsafe fn act(hwnd: HWND, key: Option<u32>, action: Action) {
    let Some(state) = state(hwnd) else {
        return;
    };
    let (_, _, page) = geometry(hwnd);
    {
        let Ok(mut model) = state.try_borrow_mut() else {
            return;
        };
        let position = key.and_then(|key| model.visible.iter().position(|&index| index as u32 == key));
        match (position, action) {
            (None, Action::Focus) => {}
            (None, _) => return,
            (Some(position), action) => {
                model.select(position, page);
                let index = model.visible[position];
                let folder = model.rows[index].folder;
                let open = model.open.contains(&index);
                match action {
                    Action::Invoke if !folder => model.activate(hwnd),
                    Action::Expand if folder && !open => model.activate(hwnd),
                    Action::Collapse if folder && open => model.activate(hwnd),
                    _ => {}
                }
            }
        }
    }
    if matches!(action, Action::Focus | Action::Select) {
        SetFocus(hwnd);
    }
    InvalidateRect(hwnd, null(), 0);
}
