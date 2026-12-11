//! Settings as UI Automation sees it: pages as tabs, switches as toggle
//! switches, segments and colour swatches as radio buttons, pill menus as
//! menu buttons with their choice, sliders with their range. Names and
//! help come from the same row model (`model`) the sheet paints.

use super::*;
use crate::access::{Action, Element, Model, Range, Role};
use crate::uia;
use std::collections::HashMap;

/// Attach every owner-drawn control and slider of the sheet, and name the
/// native fields and lists by their painted labels.
pub(super) unsafe fn install(hwnd: HWND) {
    let mut child = GetWindow(hwnd, GW_CHILD);
    while !child.is_null() {
        if uia::is_button(child) || is_slider(child) {
            uia::attach(child, |control| describe(control), |control, _, action| act(control, action));
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    let tr = crate::i18n::tr;
    for (id, name) in [
        (SEED, tr("Custom color")),
        (PY_SPEC, tr("Install a package")),
        (PY_LIST, tr("Python to use")),
        (PY_PACKAGES, tr("Installed")),
    ] {
        uia::label(GetDlgItem(hwnd, id), name);
    }
}

unsafe fn is_slider(hwnd: HWND) -> bool {
    let mut class = [0u16; 32];
    let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&class[..length]) == "RezeSettingsSlider"
}

unsafe fn text(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

/// Each control's row on the current page: its label and help line.
fn rows(state: &Dialog) -> HashMap<i32, (String, String)> {
    let (_, groups) = model(state, state.page.get());
    let mut found = HashMap::new();
    for group in groups {
        for row in group.rows {
            let ids = row.right.iter().map(|&(id, _)| id).chain(row.lines.iter().flatten().map(|&(id, _, _)| id));
            for id in ids.collect::<Vec<_>>() {
                found.insert(id, (row.label.clone(), row.help.clone()));
            }
        }
    }
    found
}

unsafe fn describe(control: HWND) -> Option<Model> {
    let state = (GetWindowLongPtrW(GetParent(control), GWLP_USERDATA) as *const Dialog).as_ref()?;
    if state.python.try_borrow_mut().is_err() {
        return None;
    }
    let id = GetDlgCtrlID(control);
    let values = state.values.get();
    let rows = rows(state);
    let (row, help) = rows.get(&id).cloned().unwrap_or_default();
    // A row label may carry the value ("Text size: 120%"); the value is
    // the slider's own.
    let row_name = row.split(": ").next().unwrap_or_default().to_owned();
    let caption = text(control);
    let key = id as u32;
    let element = if is_slider(control) {
        let (low, high, step) = slider_range(id);
        Element::new(key, Role::Slider, row_name).range(Range {
            value: GetWindowLongPtrW(control, GWLP_USERDATA) as f64,
            min: low as f64,
            max: high as f64,
            small: step as f64,
            large: (step * 4) as f64,
        })
    } else if is_switch(id) {
        let name = if row.is_empty() { caption } else { row };
        Element::new(key, Role::Switch, name).toggled(GetWindowLongPtrW(control, GWLP_USERDATA) != 0)
    } else if is_choice(id) {
        let index = GetWindowLongPtrW(control, GWLP_USERDATA) as usize;
        Element::new(key, Role::MenuButton, row_name).value(choices(id).get(index).cloned().unwrap_or_default())
    } else if let Some(first) = segment_group(id) {
        let selected = match first {
            WORKSPACE => OPTIONS[(id - WORKSPACE) as usize].0 == values.theme,
            STUDY => OPTIONS[(id - STUDY) as usize].0 == values.fullscreen,
            _ => (id - TEXT_SIZE) as u8 == values.preferences.interface_size.min(3),
        };
        Element::new(key, Role::RadioButton, format!("{row_name}: {caption}"))
            .selected(selected)
            .position((id - first) as usize, 4)
    } else if (SWATCH..SWATCH + SWATCHES.len() as i32).contains(&id) {
        let index = (id - SWATCH) as usize;
        let chosen = index == values.accent && !values.preferences.imported_theme;
        Element::new(key, Role::RadioButton, caption)
            .selected(chosen)
            .position(index, SWATCHES.len())
            .help(accents::kind_label(SWATCHES[index].2))
    } else if (NAV..NAV + PAGES.len() as i32).contains(&id) {
        let index = (id - NAV) as usize;
        Element::new(key, Role::TabItem, caption)
            .selected(index == state.page.get())
            .position(index, PAGES.len())
    } else if id == CLOSE {
        Element::new(key, Role::Button, caption).shortcut("Esc")
    } else {
        Element::new(key, Role::Button, caption)
    };
    let element = if element.help.is_empty() && !help.is_empty() { element.help(help) } else { element };
    Some(Model::single(element))
}

unsafe fn act(control: HWND, action: Action) {
    match action {
        Action::Focus => {
            SetFocus(control);
        }
        Action::SetValue(value) if is_slider(control) => slider_set(control, value.round() as i32, true),
        Action::Invoke | Action::Toggle | Action::Select => {
            uia::press(control);
        }
        _ => {}
    }
}
