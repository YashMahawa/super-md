//! Editable keyboard shortcuts, as Qt's Settings → Keyboard shortcuts: the
//! same actions, labels and order (`ui/shortcuts.py`), one recorded
//! combination per action, conflict checks and a reset to defaults. Only
//! actions this edition has are listed; text-editing keys (copy, paste,
//! undo …) stay the toolkit's own.
use gtk::{gdk, glib, glib::translate::IntoGlib, prelude::*};
use crate::i18n::{n_, tr};

pub(super) struct Shortcut {
    pub id: &'static str,
    pub label: &'static str,
    /// The detailed action name the binding drives.
    pub action: &'static str,
    pub defaults: &'static [&'static str],
}

const fn entry(
    id: &'static str,
    label: &'static str,
    action: &'static str,
    defaults: &'static [&'static str],
) -> Shortcut {
    Shortcut { id, label, action, defaults }
}

pub(super) const SHORTCUTS: &[Shortcut] = &[
    entry("new_window", n_("New window"), "app.new-window", &["<Control>n", "<Control><Shift>n"]),
    entry("new_note", n_("New note"), "note.new-note", &["<Control>t"]),
    entry("open", n_("Open note"), "note.open", &["<Control>o"]),
    entry("save", n_("Save note"), "note.save", &["<Control>s"]),
    entry("save_as", n_("Save as"), "note.save-as", &["<Control><Shift>s"]),
    entry("redo", n_("Redo"), "note.redo", &["<Control>y"]),
    entry("find", n_("Find in note"), "note.find", &["<Control>f"]),
    entry("replace", n_("Find and replace"), "note.replace", &["<Control>h"]),
    entry("find-word", n_("Match whole word"), "note.find-word", &["<Alt>w"]),
    entry("find-regex", n_("Regular expression"), "note.find-regex", &["<Alt>r"]),
    entry("find_next", n_("Find next match"), "note.find-next", &["F3"]),
    entry("find_previous", n_("Find previous match"), "note.find-previous", &["<Shift>F3"]),
    entry("quick_switcher", n_("Quick switcher"), "note.quick-switcher", &["<Control>p"]),
    entry("search_folder", n_("Search across notes"), "note.search-workspace", &["<Control><Shift>f"]),
    entry("close_tab", n_("Close note tab"), "win.close-tab", &["<Control>w"]),
    entry("next_tab", n_("Next tab"), "win.next-tab", &["<Control>Tab", "<Control>Page_Down"]),
    entry("previous_tab", n_("Previous tab"), "win.previous-tab", &["<Control><Shift>Tab", "<Control>Page_Up"]),
    entry("move_tab_left", n_("Move tab left"), "win.move-tab-left", &["<Control><Shift>Page_Up"]),
    entry("move_tab_right", n_("Move tab right"), "win.move-tab-right", &["<Control><Shift>Page_Down"]),
    entry("reopen_tab", n_("Reopen closed tab"), "note.reopen-tab", &["<Control><Shift>t"]),
    entry("tab_1", n_("Switch to tab 1"), "win.tab(1)", &["<Control>1"]),
    entry("tab_2", n_("Switch to tab 2"), "win.tab(2)", &["<Control>2"]),
    entry("tab_3", n_("Switch to tab 3"), "win.tab(3)", &["<Control>3"]),
    entry("tab_4", n_("Switch to tab 4"), "win.tab(4)", &["<Control>4"]),
    entry("tab_5", n_("Switch to tab 5"), "win.tab(5)", &["<Control>5"]),
    entry("tab_6", n_("Switch to tab 6"), "win.tab(6)", &["<Control>6"]),
    entry("tab_7", n_("Switch to tab 7"), "win.tab(7)", &["<Control>7"]),
    entry("tab_8", n_("Switch to tab 8"), "win.tab(8)", &["<Control>8"]),
    entry("tab_9", n_("Switch to tab 9"), "win.tab(9)", &["<Control>9"]),
    entry("close_window", n_("Close window"), "win.close-window", &["<Control><Shift>w"]),
    entry("settings", n_("Settings"), "note.settings", &["<Control>comma"]),
    entry("fullscreen", n_("Toggle fullscreen"), "win.study", &["F11"]),
    entry("zoom_in", n_("Zoom in"), "note.zoom-in", &["<Control>plus", "<Control>equal", "<Control>KP_Add"]),
    entry("zoom_out", n_("Zoom out"), "note.zoom-out", &["<Control>minus", "<Control>KP_Subtract"]),
    entry("zoom_reset", n_("Reset zoom"), "note.zoom-reset", &["<Control>0", "<Control>KP_0"]),
    entry("typewriter_scroll", n_("Toggle typewriter scrolling"), "app.typewriter", &["<Control><Alt>t"]),
    entry("mode_live", n_("Live mode"), "note.mode-live", &["<Control><Alt>1"]),
    entry("mode_editor", n_("Source mode"), "note.mode-source", &["<Control><Alt>2"]),
    entry("mode_reader", n_("Read mode"), "note.mode-read", &["<Control><Alt>3"]),
    entry("mode_split", n_("Split mode"), "note.mode-split", &["<Control><Alt>4"]),
];

const GROUP: &str = "Shortcuts";

thread_local! {
    static RECORDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a shortcut recorder is waiting for keys (Esc then cancels it
/// rather than closing Settings).
pub(super) fn recording() -> bool {
    RECORDING.with(std::cell::Cell::get)
}

fn settings() -> glib::KeyFile {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file
}

/// The accelerators bound to `shortcut`: the saved choice (empty when
/// disabled), else the defaults.
pub(super) fn bindings(shortcut: &Shortcut) -> Vec<String> {
    settings()
        .string(GROUP, shortcut.id)
        .map(|list| list.split(' ').filter(|accel| parse(accel).is_some()).map(str::to_owned).collect())
        .unwrap_or_else(|_| shortcut.defaults.iter().map(|accel| (*accel).to_owned()).collect())
}

fn parse(accel: &str) -> Option<(gdk::Key, gdk::ModifierType)> {
    gtk::accelerator_parse(accel)
}

/// How `accel` reads on this desktop ("Ctrl+Shift+T").
pub(super) fn label(accel: &str) -> String {
    let Some((key, mods)) = parse(accel) else { return String::new() };
    // Qt's order: Ctrl, Alt, Shift, Meta, then the key.
    let mut text = String::new();
    for (mask, name) in [
        (gdk::ModifierType::CONTROL_MASK, "Ctrl+"),
        (gdk::ModifierType::ALT_MASK, "Alt+"),
        (gdk::ModifierType::SHIFT_MASK, "Shift+"),
        (gdk::ModifierType::SUPER_MASK, "Meta+"),
    ] {
        if mods.contains(mask) {
            text.push_str(name);
        }
    }
    let name = match key {
        gdk::Key::plus | gdk::Key::KP_Add => "+".to_owned(),
        gdk::Key::equal => "=".to_owned(),
        gdk::Key::minus | gdk::Key::KP_Subtract => "-".to_owned(),
        gdk::Key::comma => ",".to_owned(),
        gdk::Key::Page_Up => "PgUp".to_owned(),
        gdk::Key::Page_Down => "PgDown".to_owned(),
        gdk::Key::Escape => "Esc".to_owned(),
        _ => gtk::accelerator_get_label(key, gdk::ModifierType::empty()).to_string(),
    };
    text.push_str(&name);
    text
}

/// Qt's row text: every binding, or "Disabled".
pub(super) fn labels(shortcut: &Shortcut) -> String {
    let mut labels: Vec<String> = Vec::new();
    for text in bindings(shortcut).iter().map(|accel| label(accel)) {
        if !labels.contains(&text) {
            labels.push(text);
        }
    }
    if labels.is_empty() { tr("Disabled").to_owned() } else { labels.join("  /  ") }
}

/// The keys for shortcut `id` as menus show them ("" when disabled).
pub(super) fn hint(id: &str) -> String {
    SHORTCUTS
        .iter()
        .find(|shortcut| shortcut.id == id)
        .map(labels)
        .filter(|text| text != tr("Disabled"))
        .unwrap_or_default()
}

/// Bind every action. Shortcuts that share an action (quick switcher and
/// folder search) pool their keys.
pub(super) fn apply(app: &gtk::Application) {
    let mut actions: Vec<(&str, Vec<String>)> = Vec::new();
    for shortcut in SHORTCUTS {
        let keys = bindings(shortcut);
        match actions.iter_mut().find(|(action, _)| *action == shortcut.action) {
            Some((_, pooled)) => pooled.extend(keys),
            None => actions.push((shortcut.action, keys)),
        }
    }
    for (action, keys) in actions {
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        app.set_accels_for_action(action, &keys);
    }
}

/// Unbind everything while a combination is being recorded, so the keys
/// reach the recorder instead of running their actions.
pub(super) fn suspend(app: &gtk::Application) {
    for shortcut in SHORTCUTS {
        app.set_accels_for_action(shortcut.action, &[]);
    }
}

/// The combination for a key press, if it can be a shortcut: Qt accepts a
/// key with Ctrl, Alt or Super, a function key, or Escape.
pub(super) fn capture(key: gdk::Key, state: gdk::ModifierType) -> Result<String, &'static str> {
    let mods = state
        & (gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK);
    let key = key.to_lower();
    let function = (gdk::Key::F1.into_glib()..=gdk::Key::F35.into_glib()).contains(&key.into_glib());
    let chord = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK);
    if !chord && !function && key != gdk::Key::Escape {
        return Err(tr("Use Ctrl, Alt or a function key."));
    }
    let accel = gtk::accelerator_name(key, mods).to_string();
    if accel.is_empty() || parse(&accel).is_none() {
        return Err(tr("That key cannot be used as a shortcut."));
    }
    Ok(accel)
}

fn same(left: &str, right: &str) -> bool {
    match (parse(left), parse(right)) {
        (Some((a, am)), Some((b, bm))) => a.to_lower() == b.to_lower() && am == bm,
        _ => false,
    }
}

/// Bind `accel` (or nothing) to the shortcut `id`, refusing a combination
/// another action already uses, as Qt does.
pub(super) fn set(app: &gtk::Application, id: &str, accel: Option<&str>) -> Result<(), String> {
    let Some(shortcut) = SHORTCUTS.iter().find(|shortcut| shortcut.id == id) else {
        return Err(tr("Unknown shortcut action.").into());
    };
    if let Some(accel) = accel {
        for other in SHORTCUTS.iter().filter(|other| other.id != id && other.action != shortcut.action) {
            if bindings(other).iter().any(|bound| same(bound, accel)) {
                return Err(trf!("That shortcut conflicts with {action}.", action = tr(other.label)));
            }
        }
    }
    // Space-separated accelerators; empty means disabled.
    crate::fonts::update_settings(|file| file.set_string(GROUP, id, accel.unwrap_or("")));
    apply(app);
    Ok(())
}

pub(super) fn reset(app: &gtk::Application) {
    crate::fonts::update_settings(|file| {
        let _ = file.remove_group(GROUP);
    });
    apply(app);
}

/// Settings → Keyboard shortcuts.
pub(super) fn page(app: Option<gtk::Application>) -> gtk::Box {
    use crate::settings::{card, heading, note};
    let section = gtk::Box::new(gtk::Orientation::Vertical, 12);
    section.append(&heading(tr("Keyboard shortcuts")));
    section.append(&note(tr(
        "Select a shortcut, then press the combination you want. Ctrl, Alt and function keys are supported. Backspace disables a shortcut.",
    )));
    let Some(app) = app else { return section };
    let list = card();
    let mut recorders: Vec<gtk::Button> = Vec::new();
    for shortcut in SHORTCUTS {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
        row.add_css_class("appearance-row");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        line.append(&gtk::Label::builder().label(tr(shortcut.label)).xalign(0.0).hexpand(true).wrap(true).build());
        let recorder = gtk::Button::builder()
            .label(labels(shortcut))
            .width_request(230)
            .css_classes(["shortcut-recorder"])
            .build();
        recorder.update_property(&[gtk::accessible::Property::Label(&trf!(
            "{action}: {keys}. Activate to change.",
            action = tr(shortcut.label),
            keys = labels(shortcut)
        ))]);
        line.append(&recorder);
        row.append(&line);
        let message = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).css_classes(["shortcut-message"]).build();
        row.append(&message);
        list.append(&row);
        attach_recorder(&app, shortcut, &recorder, &message);
        recorders.push(recorder);
    }
    section.append(&list);
    let reset_button = gtk::Button::with_label(tr("Reset shortcuts to defaults"));
    reset_button.add_css_class("settings-tonal");
    reset_button.set_hexpand(true);
    let target = app.downgrade();
    reset_button.connect_clicked(move |_| {
        let Some(app) = target.upgrade() else { return };
        reset(&app);
        for (shortcut, recorder) in SHORTCUTS.iter().zip(&recorders) {
            recorder.set_label(&labels(shortcut));
        }
    });
    section.append(&reset_button);
    section
}

fn attach_recorder(app: &gtk::Application, shortcut: &'static Shortcut, recorder: &gtk::Button, message: &gtk::Label) {
    let recording = std::rc::Rc::new(std::cell::Cell::new(false));
    let stop = {
        let (app, recording, recorder) = (app.downgrade(), recording.clone(), recorder.downgrade());
        move || {
            if !recording.replace(false) {
                return;
            }
            RECORDING.with(|flag| flag.set(false));
            if let Some(app) = app.upgrade() {
                apply(&app);
            }
            if let Some(recorder) = recorder.upgrade() {
                recorder.remove_css_class("recording");
                recorder.set_label(&labels(shortcut));
            }
        }
    };
    let stop = std::rc::Rc::new(stop);
    {
        let (app, recording, message) = (app.downgrade(), recording.clone(), message.clone());
        recorder.connect_clicked(move |recorder| {
            if recording.replace(true) {
                return;
            }
            RECORDING.with(|flag| flag.set(true));
            if let Some(app) = app.upgrade() {
                suspend(&app);
            }
            message.set_visible(false);
            recorder.add_css_class("recording");
            recorder.set_label(tr("Press a shortcut · Esc to cancel"));
            recorder.grab_focus();
        });
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (app, recording, message, stop) = (app.downgrade(), recording.clone(), message.clone(), stop.clone());
        keys.connect_key_pressed(move |_, key, _, state| {
            if !recording.get() {
                return glib::Propagation::Proceed;
            }
            let Some(app) = app.upgrade() else { return glib::Propagation::Proceed };
            if matches!(
                key,
                gdk::Key::Control_L | gdk::Key::Control_R | gdk::Key::Shift_L | gdk::Key::Shift_R
                    | gdk::Key::Alt_L | gdk::Key::Alt_R | gdk::Key::Super_L | gdk::Key::Super_R
                    | gdk::Key::Meta_L | gdk::Key::Meta_R | gdk::Key::ISO_Level3_Shift
            ) {
                return glib::Propagation::Stop;
            }
            let plain = !state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK | gdk::ModifierType::SHIFT_MASK);
            let outcome = if key == gdk::Key::Escape && plain {
                None
            } else if matches!(key, gdk::Key::BackSpace | gdk::Key::Delete) && plain {
                Some(set(&app, shortcut.id, None))
            } else {
                match capture(key, state) {
                    Ok(accel) => Some(set(&app, shortcut.id, Some(&accel))),
                    Err(error) => {
                        message.set_label(error);
                        message.set_visible(true);
                        return glib::Propagation::Stop;
                    }
                }
            };
            if let Some(Err(error)) = outcome {
                message.set_label(&error);
                message.set_visible(true);
            }
            stop();
            glib::Propagation::Stop
        });
    }
    recorder.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    focus.connect_leave(move |_| stop());
    recorder.add_controller(focus);
}
