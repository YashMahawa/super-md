//! Startup and reading continuity, as the Qt edition's `startup.json`,
//! drafts and `reading-positions.json`:
//!
//! * "+" opens an unsaved Untitled note; the first save asks where to keep it.
//! * Open tabs, the active tab and unsaved drafts come back at the next start
//!   ("On startup: Restore previous tabs", the Qt default).
//! * Each note reopens where it was last read.

use crate::DocumentWindow;
use crate::i18n::tr;
use gtk::{gio, glib, prelude::*};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const POSITION_LIMIT: usize = 200;

thread_local! {
    /// Untitled notes not yet written anywhere, by URI.
    static UNTITLED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static PENDING: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// Set once the last window closes, so its tabs stay in the session.
    static FROZEN: Cell<bool> = const { Cell::new(false) };
    static POSITIONS: RefCell<Option<Vec<(String, String, u32)>>> = const { RefCell::new(None) };
    static POSITIONS_PENDING: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

fn config(name: &str) -> PathBuf {
    glib::user_config_dir().join("super-md").join(name)
}

fn settings() -> glib::KeyFile {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file
}

/// Qt's "On startup": "restore" (default) or "new".
pub(super) fn restores_tabs() -> bool {
    settings().string("Session", "Startup").map_or(true, |value| value != "new")
}

/// Qt's "Restore reading position" (default on).
pub(super) fn restores_positions() -> bool {
    settings().boolean("Session", "RestorePosition").unwrap_or(true)
}

/// Qt's "Autosave existing notes" (default on).
pub(super) fn autosaves() -> bool {
    settings().boolean("Writing", "Autosave").unwrap_or(true)
}

/// The Writing settings Qt keeps above "Writing assistance": autosave,
/// reading position, typewriter scrolling, startup and new-note folder.
pub(super) fn writing_controls(root: &gtk::Overlay) -> gtk::Box {
    use crate::settings::{card, glyph_button, note, switch_row};
    let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let switches = card();
    switches.append(&switch_row(tr("Autosave existing notes"), None, autosaves(), |on| {
        crate::fonts::update_settings(|file| file.set_boolean("Writing", "Autosave", on));
    }));
    switches.append(&switch_row(tr("Continue from the last reading position"), None, restores_positions(), |on| {
        crate::fonts::update_settings(|file| file.set_boolean("Session", "RestorePosition", on));
    }));
    switches.append(&switch_row(
        tr("Typewriter scrolling"),
        Some(tr("Off by default. Vertically centers the active line in Source, Split and Live while typing.")),
        crate::source_chrome::typewriter(),
        crate::source_chrome::set_typewriter,
    ));
    column.append(&switches);

    let startup = card();
    let row = gtk::Box::new(gtk::Orientation::Vertical, 10);
    row.add_css_class("appearance-row");
    row.append(&gtk::Label::builder().label(tr("On startup")).xalign(0.0).build());
    let choice = crate::choice::ChoiceField::from_strings(&[tr("Restore previous tabs"), tr("Open a new blank note")]);
    choice.widget().update_property(&[gtk::accessible::Property::Description(tr("On startup"))]);
    choice.set_selected(u32::from(!restores_tabs()));
    choice.connect_selected_notify(|choice| {
        let value = if choice.selected() == 1 { "new" } else { "restore" };
        crate::fonts::update_settings(|file| file.set_string("Session", "Startup", value));
    });
    row.append(choice.widget());
    row.append(&note(tr("Unsaved drafts are recovered in either mode. Welcome is shown only on first use.")));
    startup.append(&row);

    let row = gtk::Box::new(gtk::Orientation::Vertical, 10);
    row.add_css_class("appearance-row");
    row.append(&gtk::Label::builder().label(tr("New note location")).xalign(0.0).css_classes(["settings-strong"]).build());
    let location = glyph_button("smd-folder-symbolic", &location_label());
    location.set_halign(gtk::Align::Fill);
    if let Some(content) = location.child() {
        content.set_halign(gtk::Align::Center);
    }
    location.add_css_class("settings-tonal");
    location.set_tooltip_text(Some(&location_label()));
    let parent = root.clone();
    location.connect_clicked(move |button| {
        let dialog = gtk::FileDialog::builder()
            .title(tr("New note location"))
            .modal(true)
            .initial_folder(&new_note_folder())
            .build();
        let window = parent.root().and_downcast::<gtk::Window>();
        let button = button.clone();
        dialog.select_folder(window.as_ref(), gio::Cancellable::NONE, move |result| {
            let Some(path) = result.ok().and_then(|folder| folder.path()) else { return };
            crate::fonts::update_settings(|file| {
                file.set_string("Session", "NewNoteLocation", &path.to_string_lossy());
            });
            let text = location_label();
            button.set_tooltip_text(Some(&text));
            if let Some(label) = button
                .child()
                .and_then(|content| content.last_child())
                .and_downcast::<gtk::Label>()
            {
                label.set_label(&text);
            }
        });
    });
    row.append(&location);
    row.append(&note(tr("New notes stay recoverable until you choose a file. Empty untitled notes are discarded.")));
    startup.append(&row);
    column.append(&startup);
    column
}

/// The folder shown on the "New note location" button: the chosen folder,
/// or "Downloads" while none is set (Qt's wording).
fn location_label() -> String {
    settings()
        .string("Session", "NewNoteLocation")
        .ok()
        .filter(|path| !path.is_empty())
        .map_or_else(|| tr("Downloads").to_owned(), |path| path.to_string())
}

/// The mode last chosen, for newly opened notes (Qt's `readingMode`).
pub(super) fn last_mode() -> crate::Mode {
    match settings().string("Session", "Mode").as_deref() {
        Ok("live") => crate::Mode::Live,
        Ok("source") => crate::Mode::Source,
        Ok("split") => crate::Mode::Split,
        _ => crate::Mode::Read,
    }
}

/// Where a new note is first offered to be saved: Qt's `newNoteLocation`,
/// else Downloads, else home.
pub(super) fn new_note_folder() -> gio::File {
    settings()
        .string("Session", "NewNoteLocation")
        .ok()
        .map(|path| PathBuf::from(path.as_str()))
        .filter(|path| path.is_dir())
        .or_else(|| glib::user_special_dir(glib::UserDirectory::Downloads).filter(|path| path.is_dir()))
        .map_or_else(|| gio::File::for_path(glib::home_dir()), gio::File::for_path)
}

/// A fresh Untitled note path that is neither on disk nor already open.
pub(super) fn untitled_file() -> gio::File {
    let folder = new_note_folder();
    let file = (1..)
        .map(|n| {
            let name = if n == 1 { format!("{}.md", tr("Untitled")) } else { format!("{} {n}.md", tr("Untitled")) };
            folder.child(name)
        })
        .find(|file| {
            !file.query_exists(gio::Cancellable::NONE)
                && !UNTITLED.with(|known| known.borrow().contains(file.uri().as_str()))
        })
        .expect("an unused Untitled name");
    UNTITLED.with(|known| known.borrow_mut().insert(file.uri().into()));
    file
}

pub(super) fn is_untitled(file: &gio::File) -> bool {
    UNTITLED.with(|known| known.borrow().contains(file.uri().as_str()))
}

pub(super) fn forget_untitled(file: &gio::File) {
    UNTITLED.with(|known| known.borrow_mut().remove(file.uri().as_str()));
}

/// A window opened again after the last one closed (the app kept running).
pub(super) fn thaw() {
    FROZEN.with(|frozen| frozen.set(false));
}

/// Save the open tabs soon (Qt's 800 ms recovery timer).
pub(super) fn schedule() {
    if FROZEN.with(Cell::get) {
        return;
    }
    PENDING.with(|pending| {
        if let Some(source) = pending.borrow_mut().take() {
            source.remove();
        }
        *pending.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(800), || {
            PENDING.with(|pending| pending.borrow_mut().take());
            write();
        }));
    });
}

/// Save the open tabs and reading positions now: a window is closing.
/// Closing the last window keeps its tabs for the next start.
pub(super) fn flush(last_window: bool) {
    if FROZEN.with(Cell::get) {
        return;
    }
    PENDING.with(|pending| {
        if let Some(source) = pending.borrow_mut().take() {
            source.remove();
        }
    });
    crate::tabs::each_document(|document| record_position(document));
    write_positions();
    write();
    if last_window {
        FROZEN.with(|frozen| frozen.set(true));
    }
}

fn write() {
    let windows: Vec<Value> = crate::tabs::session_windows()
        .into_iter()
        .filter(|(tabs, _)| !tabs.is_empty())
        .map(|(tabs, active)| {
            let tabs: Vec<Value> = tabs
                .into_iter()
                .map(|(file, untitled, draft)| json!({ "uri": file.uri().as_str(), "untitled": untitled, "draft": draft }))
                .collect();
            json!({ "active": active, "tabs": tabs })
        })
        .collect();
    let path = config("native-gtk-session.json");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let bytes = serde_json::to_vec(&json!({ "version": 1, "windows": windows })).unwrap_or_default();
    if let Err(error) = gio::File::for_path(&path).replace_contents(
        &bytes,
        None,
        false,
        gio::FileCreateFlags::PRIVATE,
        gio::Cancellable::NONE,
    ) {
        eprintln!("Could not save open tabs: {error}");
    }
}

/// One tab to reopen: its file, whether it was Untitled, and unsaved text.
pub(super) struct SavedTab {
    pub file: gio::File,
    pub untitled: bool,
    pub draft: Option<String>,
}

/// Reopen the previous session's windows; false when there was none.
pub(super) fn restore(app: &gtk::Application) -> bool {
    if !restores_tabs() {
        return false;
    }
    let Some(saved) = std::fs::read(config("native-gtk-session.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return false;
    };
    let mut restored = false;
    for window in saved["windows"].as_array().into_iter().flatten() {
        let saved_active = window["active"].as_u64().unwrap_or(0) as usize;
        let mut active = 0;
        let tabs: Vec<SavedTab> = window["tabs"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, tab)| {
                let uri = tab["uri"].as_str()?;
                let untitled = tab["untitled"].as_bool().unwrap_or(false);
                let draft = tab["draft"].as_str().map(str::to_owned);
                // An Untitled note is only worth restoring with its text.
                if untitled && draft.as_deref().is_none_or(str::is_empty) {
                    return None;
                }
                let file = if untitled { untitled_file() } else { gio::File::for_uri(uri) };
                Some((index, SavedTab { file, untitled, draft }))
            })
            .inspect(|(index, _)| active += usize::from(*index < saved_active))
            .map(|(_, tab)| tab)
            .collect();
        restored |= crate::tabs::restore_window(app, tabs, active);
    }
    restored
}

// ---------------------------------------------------------------- positions

fn positions() -> Vec<(String, String, u32)> {
    POSITIONS.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                std::fs::read(config("native-gtk-positions.json"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Vec<(String, String, u32)>>(&bytes).ok())
                    .unwrap_or_default()
            })
            .clone()
    })
}

fn write_positions() {
    POSITIONS_PENDING.with(|pending| {
        if let Some(source) = pending.borrow_mut().take() {
            source.remove();
        }
    });
    let entries = POSITIONS.with(|slot| slot.borrow().clone());
    let Some(entries) = entries else { return };
    let path = config("native-gtk-positions.json");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = gio::File::for_path(&path).replace_contents(
        &serde_json::to_vec(&entries).unwrap_or_default(),
        None,
        false,
        gio::FileCreateFlags::PRIVATE,
        gio::Cancellable::NONE,
    );
}

/// The view a reader sees in the note's current mode.
fn visible_view(document: &DocumentWindow) -> &gtk::TextView {
    match document.mode.get() {
        crate::Mode::Read | crate::Mode::Split => &document.preview,
        crate::Mode::Live | crate::Mode::Source => &document.editor,
    }
}

/// A short run of prose at the top of `view`, and how many times the same run
/// occurs before it. Text anchors survive formulas and pictures replacing
/// their source text after the note is rendered, unlike character offsets.
fn anchor_at_top(view: &gtk::TextView) -> Option<(String, u32)> {
    let buffer = view.buffer();
    let top = view.visible_rect().y();
    let (mut line, _) = view.line_at_y(top);
    for _ in 0..24 {
        let mut end = line;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        // Formulas and pictures are single characters here but still raw
        // source text in a freshly opened note: anchor on the longest
        // stretch between them.
        let text = buffer.slice(&line, &end, false);
        let snippet: String = text
            .split('\u{FFFC}')
            .max_by_key(|part| part.chars().filter(|c| c.is_alphanumeric()).count())
            .unwrap_or_default()
            .trim()
            // Markdown markers differ between source and the rendered page.
            .trim_start_matches(['#', '>', '-', '*', '+', ' ', '\t'])
            .chars()
            .take(48)
            .collect::<String>()
            .trim_end()
            .to_owned();
        if snippet.chars().filter(|c| c.is_alphanumeric()).count() >= 8 {
            let mut ordinal = 0;
            let mut from = buffer.start_iter();
            let flags = gtk::TextSearchFlags::TEXT_ONLY;
            while let Some((start, after)) = from.forward_search(&snippet, flags, Some(&line)) {
                if start.offset() >= line.offset() {
                    break;
                }
                ordinal += 1;
                from = after;
            }
            return Some((snippet, ordinal));
        }
        if !line.forward_line() {
            break;
        }
    }
    None
}

fn record_position(document: &DocumentWindow) {
    if document.untitled.get() || !restores_positions() {
        return;
    }
    let view = visible_view(document);
    if !view.is_mapped() || view.buffer().char_count() == 0 {
        return;
    }
    let uri = document.file.uri().to_string();
    let anchor = anchor_at_top(view);
    let mut entries = positions();
    entries.retain(|(known, _, _)| *known != uri);
    // The very top needs no anchor.
    if let Some((snippet, ordinal)) = anchor.filter(|_| view.visible_rect().y() > 24) {
        entries.push((uri, snippet, ordinal));
    }
    let excess = entries.len().saturating_sub(POSITION_LIMIT);
    entries.drain(..excess);
    POSITIONS.with(|slot| *slot.borrow_mut() = Some(entries));
}

/// Remember where `document` is read whenever it scrolls.
pub(super) fn track_position(document: &Rc<DocumentWindow>) {
    for view in [&document.preview, &document.editor] {
        let Some(scroll) = view.vadjustment() else { continue };
        let target = Rc::downgrade(document);
        let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        scroll.connect_value_changed(move |_| {
            if let Some(source) = pending.borrow_mut().take() {
                source.remove();
            }
            let target = target.clone();
            let slot = pending.clone();
            *pending.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(500), move || {
                slot.borrow_mut().take();
                if let Some(document) = target.upgrade() {
                    record_position(&document);
                    POSITIONS_PENDING.with(|pending| {
                        if pending.borrow().is_none() {
                            *pending.borrow_mut() = Some(glib::timeout_add_local_once(
                                Duration::from_millis(1500),
                                || {
                                    POSITIONS_PENDING.with(|pending| pending.borrow_mut().take());
                                    write_positions();
                                },
                            ));
                        }
                    });
                }
            }));
        });
    }
}

/// Keep the reader's place when the mode changes: anchor on the prose at
/// the top of the view being left, then find it in the view being shown.
pub(super) fn carry_position(document: &Rc<DocumentWindow>, change: impl FnOnce()) {
    let left = visible_view(document);
    let scrolled = left.visible_rect().y() > 24;
    let anchor = scrolled.then(|| anchor_at_top(left)).flatten();
    let fraction = left.vadjustment().map(|a| {
        let range = (a.upper() - a.page_size()).max(1.0);
        (a.value() / range).clamp(0.0, 1.0)
    });
    change();
    if !scrolled {
        return;
    }
    let target = Rc::downgrade(document);
    let frames = Cell::new(0);
    document.toolbar.add_tick_callback(move |_, _| {
        let Some(document) = target.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let view = visible_view(&document);
        frames.set(frames.get() + 1);
        // Wait two frames for the new view's layout (and Read's render).
        if !view.is_mapped() || view.buffer().char_count() == 0 || frames.get() < 3 {
            return if frames.get() < 240 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break };
        }
        let buffer = view.buffer();
        let mut found = None;
        if let Some((snippet, ordinal)) = &anchor {
            let mut from = buffer.start_iter();
            for _ in 0..=*ordinal {
                match from.forward_search(snippet, gtk::TextSearchFlags::TEXT_ONLY, None) {
                    Some((start, after)) => {
                        found = Some(start);
                        from = after;
                    }
                    None => break,
                }
            }
        }
        if let (Some(at), Some(reader)) = (found, view.downcast_ref::<crate::decorations::ReaderView>()) {
            reader.jump(&at, 0.0);
        } else if let (Some(fraction), Some(scroll)) = (fraction, view.vadjustment()) {
            scroll.set_value(fraction * (scroll.upper() - scroll.page_size()).max(0.0));
        }
        glib::ControlFlow::Break
    });
}

/// Scroll a just-opened note back to where it was last read, once its
/// reader has content.
pub(super) fn restore_position(document: &Rc<DocumentWindow>) {
    if document.untitled.get() || !restores_positions() {
        return;
    }
    let uri = document.file.uri().to_string();
    let Some((_, snippet, ordinal)) = positions().into_iter().find(|(known, _, _)| *known == uri) else {
        return;
    };
    let target = Rc::downgrade(document);
    let frames = Cell::new(0);
    document.toolbar.add_tick_callback(move |_, _| {
        let Some(document) = target.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let view = visible_view(&document);
        if !view.is_mapped() {
            // A background tab restores when it is first shown.
            return glib::ControlFlow::Continue;
        }
        frames.set(frames.get() + 1);
        if view.buffer().char_count() == 0 {
            return if frames.get() < 240 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break };
        }
        let buffer = view.buffer();
        let mut from = buffer.start_iter();
        let mut found = None;
        for _ in 0..=ordinal {
            match from.forward_search(&snippet, gtk::TextSearchFlags::TEXT_ONLY, None) {
                Some((start, after)) => {
                    found = Some(start);
                    from = after;
                }
                None => break,
            }
        }
        if let (Some(at), Some(reader)) = (found, view.downcast_ref::<crate::decorations::ReaderView>()) {
            reader.jump(&at, 0.0);
        }
        glib::ControlFlow::Break
    });
}
