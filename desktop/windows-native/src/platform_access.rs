//! The main window's controls as UI Automation sees them: the toolbar and
//! title buttons, the Live/Source/Read switch, zoom, the find card, the
//! tab strip and fullscreen's study bar. Each model is filled from the
//! same state and layout (`tab_rects`, `study_buttons`) the drawing uses.

use super::*;
use crate::access::{self, Action, Element, Model, Range, Rect, Role};
use crate::uia;

fn rect(rect: RECT) -> Rect {
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

fn tr(text: &str) -> String {
    crate::i18n::tr(text).to_owned()
}

/// Attach every custom-drawn control of the main window.
pub(super) unsafe fn install(window: &Window, parent: HWND) {
    let window = window as *const Window;
    let mut child = GetWindow(parent, GW_CHILD);
    while !child.is_null() {
        if uia::is_button(child) {
            uia::attach(
                child,
                move |button| Some(Model::single(button_element(&*window, button))),
                move |button, _, action| button_action(&*window, button, action),
            );
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    let window_ref = &*window;
    uia::label(GetDlgItem(parent, FIND_ENTRY as i32), &tr("Find in this note"));
    uia::label(GetDlgItem(parent, REPLACE_ENTRY as i32), &tr("Replace with"));
    uia::attach(
        window_ref.tabs.get(),
        move |tabs| Some(tab_model(&*window, tabs)),
        move |tabs, key, action| tab_action(&*window, tabs, key, action),
    );
    uia::attach(
        window_ref.study.get(),
        move |study| Some(study_model(&*window, study)),
        move |study, key, action| {
            if action == Action::Focus {
                return;
            }
            if let Some(id) = key {
                SendMessageW(GetParent(study), WM_COMMAND, id as usize, 0);
                InvalidateRect(study, null(), 0);
            }
        },
    );
}

/// The Live and Source editor: Rich Edit answers UI Automation itself;
/// it only needs the name its mode gives it.
pub(super) unsafe fn label_editor(source: HWND) {
    uia::label(source, &tr("Note editor"));
}

const MODES: [usize; 4] = [LIVE, SOURCE, READ, SPLIT];

fn shortcut(id: usize) -> &'static str {
    match id {
        OPEN => "Ctrl+O",
        SAVE => "Ctrl+S",
        UNDO => "Ctrl+Z",
        REDO => "Ctrl+Y",
        FIND => "Ctrl+F",
        SETTINGS => "Ctrl+Comma",
        FULLSCREEN => "F11",
        ZOOM_RESET => "Ctrl+0",
        FIND_PREVIOUS => "Shift+F3",
        FIND_NEXT => "F3",
        FIND_CLOSE => "Esc",
        FIND_WORD => "Alt+W",
        FIND_REGEX => "Alt+R",
        REPLACE_TOGGLE => "Ctrl+H",
        _ => "",
    }
}

/// One toolbar, title or find button, from the state `draw_button` paints.
unsafe fn button_element(window: &Window, button: HWND) -> Element {
    let id = GetDlgCtrlID(button) as usize;
    let parent = GetParent(button);
    let name = TOOLBAR
        .iter()
        .chain(FIND_ACTIONS)
        .chain(REPLACE_ACTIONS)
        .find(|&&(command, _)| command == id)
        .map_or_else(String::new, |&(_, name)| tr(name));
    let options = window.find_options.get();
    let center_lock = window.session.borrow().center_lock.unwrap_or(true);
    let element = |role| Element::new(id as u32, role, name.clone());
    let element = match id {
        LIVE | SOURCE | READ | SPLIT => {
            let shown: Vec<usize> = MODES
                .iter()
                .copied()
                .filter(|&mode| IsWindowVisible(GetDlgItem(parent, mode as i32)) != 0)
                .collect();
            let selected = matches!(
                (id, window.mode.get()),
                (READ, Mode::Read) | (LIVE, Mode::Live) | (SOURCE, Mode::Source) | (SPLIT, Mode::Split)
            );
            element(Role::RadioButton)
                .selected(selected)
                .position(shown.iter().position(|&mode| mode == id).unwrap_or(0), shown.len())
                .help(tr("Editing mode"))
        }
        SIDEBAR => element(Role::ToggleButton).toggled(window.sidebar_open.get()),
        CENTER_LOCK => element(Role::ToggleButton).toggled(center_lock),
        FULLSCREEN => element(Role::ToggleButton).toggled(window.fullscreen.get().is_some()),
        FIND_CASE => element(Role::ToggleButton).toggled(options.case),
        FIND_WORD => element(Role::ToggleButton).toggled(options.word),
        FIND_REGEX => element(Role::ToggleButton).toggled(options.regex),
        REPLACE_TOGGLE => element(Role::ToggleButton).toggled(window.replace_shown.get()),
        ZOOM_SLIDER => element(Role::Slider).range(Range {
            value: window.zoom.get() as f64,
            min: 40.0,
            max: 300.0,
            small: 5.0,
            large: 10.0,
        }),
        ZOOM_RESET => Element::new(id as u32, Role::Button, format!("{} ({}%)", name, window.zoom.get())),
        FIND_STATUS => Element::new(id as u32, Role::Text, window.find_status.borrow().clone()),
        MAXIMIZE if IsZoomed(parent) != 0 => Element::new(id as u32, Role::Button, tr("Restore")),
        _ => element(Role::Button),
    };
    element.shortcut(shortcut(id))
}

unsafe fn button_action(window: &Window, button: HWND, action: Action) {
    match action {
        Action::Focus => {
            SetFocus(button);
        }
        Action::SetValue(value) if GetDlgCtrlID(button) as usize == ZOOM_SLIDER => {
            window.set_zoom(value.round() as usize);
        }
        Action::Invoke | Action::Toggle | Action::Select => {
            uia::press(button);
        }
        _ => {}
    }
}

/// The tab strip from `tab_rects`, as `draw_tabs` lays it out.
unsafe fn tab_model(window: &Window, tabs: HWND) -> Model {
    let (shown, plus) = window.tab_rects(tabs);
    let shown: Vec<(usize, Rect)> = shown.into_iter().map(|(index, area)| (index, rect(area))).collect();
    let names: Vec<String> = window
        .tab_names
        .borrow()
        .iter()
        .map(|name| String::from_utf16_lossy(&name[..name.len().saturating_sub(1)]))
        .collect();
    access::tab_strip(
        access::TabView {
            names: &names,
            shown: &shown,
            plus: rect(plus),
            active: window.active.get(),
            focused: GetFocus() == tabs,
            close_width: window.scale(tabs, 36),
        },
        [&tr("Note tabs"), &tr("Close"), &tr("New tab")],
    )
}

unsafe fn tab_action(window: &Window, tabs: HWND, key: Option<u32>, action: Action) {
    let parent = GetParent(tabs);
    match (key.and_then(access::tab_of), key, action) {
        (_, None, Action::Focus) => {
            SetFocus(tabs);
        }
        (Some((index, false)), _, Action::Select | Action::Focus) => {
            window.select(parent, index);
            SetFocus(tabs);
        }
        (Some((index, true)), _, Action::Invoke) => window.close_tab_at(parent, index),
        (None, Some(access::NEW_TAB), Action::Invoke) => window.new_tab(parent),
        _ => {}
    }
}

/// Fullscreen's study bar: the note's name and its buttons.
unsafe fn study_model(window: &Window, study: HWND) -> Model {
    let center_lock = window.session.borrow().center_lock.unwrap_or(true);
    let mut items = vec![Element::new(0, Role::Text, label(&window.document.borrow()))];
    for (id, area) in window.study_buttons(study) {
        let name = STUDY_BUTTONS.iter().find(|&&(command, _)| command == id).map_or("", |&(_, name)| name);
        let mut item = Element::new(id as u32, Role::Button, tr(name)).at(rect(area));
        if id == CENTER_LOCK {
            item = Element { role: Role::ToggleButton, ..item }.toggled(center_lock);
        }
        items.push(item.shortcut(match id {
            SAVE => "Ctrl+S",
            FULLSCREEN => "Esc",
            _ => "",
        }));
    }
    Model { root: Element::new(0, Role::Group, ""), items }
}
