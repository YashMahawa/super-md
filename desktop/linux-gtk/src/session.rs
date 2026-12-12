//! Startup and reading continuity, as the Qt edition's `startup.json`,
//! drafts and `reading-positions.json`:
//!
//! * "+" opens an unsaved Untitled note; the first save asks where to keep it.
//! * Open tabs, the active tab and unsaved drafts come back at the next start
//!   ("On startup: Restore previous tabs", the Qt default).
//! * Each note reopens where it was last read.

use crate::DocumentWindow;
use crate::fonts::settings;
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
    crate::app_dirs::config().join(name)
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
    crate::glass::tip(&location, &location_label());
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
            crate::glass::tip(&button, &text);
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
    drain_writes();
    if last_window {
        FROZEN.with(|frozen| frozen.set(true));
    }
}

// Recovery snapshots must reach disk in submission order. On close, wait
// for the final snapshot so an older autosave cannot overwrite it.
type Job = Box<dyn FnOnce() + Send>;
static WRITER: std::sync::LazyLock<std::sync::mpsc::Sender<Job>> = std::sync::LazyLock::new(|| {
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    std::thread::spawn(move || {
        for job in rx {
            job();
        }
    });
    tx
});

fn drain_writes() {
    let (done, wait) = std::sync::mpsc::channel();
    if WRITER.send(Box::new(move || { let _ = done.send(()); })).is_ok() {
        let _ = wait.recv();
    }
}

fn save(path: PathBuf, snapshot: impl FnOnce() -> Vec<u8> + Send + 'static) {
    let job: Job = Box::new(move || {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(error) = gio::File::for_path(path).replace_contents(
            &snapshot(), None, false, gio::FileCreateFlags::PRIVATE, gio::Cancellable::NONE,
        ) {
            eprintln!("Could not save session: {error}");
        }
    });
    if let Err(job) = WRITER.send(job) {
        (job.0)();
    }
}

#[test]
fn ordered_session_writes_drain_before_exit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");
    let main = std::thread::current().id();
    let (tx, rx) = std::sync::mpsc::channel();
    save(path.clone(), move || {
        let _ = tx.send(std::thread::current().id());
        b"old".to_vec()
    });
    save(path.clone(), || b"new".to_vec());
    drain_writes();
    assert_ne!(rx.recv().unwrap(), main);
    assert_eq!(std::fs::read(path).unwrap(), b"new");
}

fn write() {
    let windows: Vec<_> = crate::tabs::session_windows()
        .into_iter()
        .filter(|(tabs, _)| !tabs.is_empty())
        .map(|(tabs, active)| {
            let tabs: Vec<_> = tabs.into_iter()
                .map(|(file, untitled, draft)| (file.uri().to_string(), untitled, draft))
                .collect();
            (tabs, active)
        })
        .collect();
    save(config("native-gtk-session.json"), move || {
        let windows: Vec<Value> = windows.into_iter().map(|(tabs, active)| {
            let tabs: Vec<Value> = tabs.into_iter()
                .map(|(uri, untitled, draft)| json!({ "uri": uri, "untitled": untitled, "draft": draft }))
                .collect();
            json!({ "active": active, "tabs": tabs })
        }).collect();
        serde_json::to_vec(&json!({ "version": 1, "windows": windows })).unwrap_or_default()
    });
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
    save(config("native-gtk-positions.json"), move || {
        serde_json::to_vec(&entries).unwrap_or_default()
    });
}

/// The view a reader sees in the note's current mode.
fn visible_view(document: &DocumentWindow) -> &gtk::TextView {
    match document.mode.get() {
        crate::Mode::Read | crate::Mode::Split => &document.preview,
        crate::Mode::Live | crate::Mode::Source => &document.editor,
    }
}

/// Where a reader is: a short run of prose at the top of the view, which
/// occurrence of it that is, how many there are, how far through the text
/// it sits and how far the viewport's top is below its line. Text survives
/// formulas, tables and pictures replacing their source, a re-render and a
/// change of mode, unlike character offsets or line numbers.
#[derive(Clone, Debug)]
pub(super) struct Anchor {
    snippet: String,
    ordinal: u32,
    total: u32,
    fraction: f64,
    below: i32,
}

/// The longest stretch of plain words in `text`, without the characters
/// that differ between a note's source and its rendered page (Markdown
/// markers, bullets, TeX, formula and picture placeholders). Its outer
/// words are dropped when cut by markup (`at $f = …$` reads `at f`).
fn plain_words(text: &str, whole: bool) -> Option<String> {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, ' ' | ',' | '.' | ';' | '\'' | '?' | '!');
    let mut best: Option<(usize, String)> = None;
    let mut part = String::new();
    let mut start_cut = false;
    let mut chars = text.chars().peekable();
    loop {
        let next = chars.next();
        if let Some(c) = next.filter(|c| plain(*c)) {
            part.push(c);
            continue;
        }
        // A word touching the markup may read differently in the source.
        let end_cut = (next.is_some() || !whole) && !part.ends_with(char::is_whitespace);
        let cut_first = start_cut && !part.starts_with(char::is_whitespace);
        let mut words: Vec<&str> = part.split_whitespace().collect();
        if words.len() >= 3 {
            if end_cut {
                words.pop();
            }
            if cut_first {
                words.remove(0);
            }
        }
        // A lone letter at either end is often a maths variable shown as
        // its source (`at f = …`) before the formula is typeset.
        while words.len() > 2 && words.last().is_some_and(|word| word.chars().count() == 1) {
            words.pop();
        }
        while words.len() > 2 && words.first().is_some_and(|word| word.chars().count() == 1) {
            words.remove(0);
        }
        let candidate = words.join(" ");
        let score = candidate.chars().filter(|c| c.is_alphanumeric()).count();
        if score > best.as_ref().map_or(0, |(best, _)| *best) {
            best = Some((score, candidate));
        }
        part.clear();
        start_cut = next.is_some_and(|c| !c.is_whitespace());
        if next.is_none() {
            break;
        }
    }
    let (score, snippet) = best?;
    // Snippets never span words that wrap differently: cut at a word.
    let mut cut = String::new();
    for word in snippet.split(' ') {
        if cut.chars().count() + word.chars().count() > 48 && !cut.is_empty() {
            break;
        }
        if !cut.is_empty() {
            cut.push(' ');
        }
        cut.push_str(word);
    }
    (score >= 8 && cut.chars().filter(|c| c.is_alphanumeric()).count() >= 8).then_some(cut)
}

/// Runs of consecutive words of `snippet`, longest first, that are still
/// distinctive (eight letters or digits or more).
fn sub_phrases(snippet: &str) -> impl Iterator<Item = String> {
    let words: Vec<String> = snippet.split(' ').map(str::to_owned).collect();
    let count = words.len();
    let letters = |phrase: &str| phrase.chars().filter(|c| c.is_alphanumeric()).count();
    (1..count).rev().flat_map(move |size| {
        // Among runs of a length, the most distinctive (longest) first.
        let mut runs: Vec<String> = (0..=count - size)
            .map(|start| words[start..start + size].join(" "))
            .filter(|phrase| letters(phrase) >= 10)
            .collect();
        runs.sort_by_key(|phrase| std::cmp::Reverse(letters(phrase)));
        runs
    })
}

fn matches(buffer: &gtk::TextBuffer, snippet: &str) -> Vec<gtk::TextIter> {
    let mut found = Vec::new();
    let mut from = buffer.start_iter();
    while let Some((start, after)) = from.forward_search(snippet, gtk::TextSearchFlags::TEXT_ONLY, None) {
        found.push(start);
        from = after;
        if found.len() >= 512 {
            break;
        }
    }
    found
}

pub(super) fn reading_anchor(view: &gtk::TextView) -> Option<Anchor> {
    let buffer = view.buffer();
    let top = view.visible_rect().y();
    let (mut line, _) = view.line_at_y(top.max(0));
    let length = f64::from(buffer.char_count().max(1));
    for _ in 0..24 {
        let mut end = line;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let text = buffer.slice(&line, &end, false);
        if let Some(snippet) = plain_words(&text, true) {
            let found = matches(&buffer, &snippet);
            let ordinal = found.iter().take_while(|start| start.offset() < line.offset()).count() as u32;
            let at = found.get(ordinal as usize).copied().unwrap_or(line);
            return Some(Anchor {
                snippet,
                ordinal,
                total: found.len() as u32,
                fraction: f64::from(at.offset()) / length,
                below: top - view.iter_location(&at).y(),
            });
        }
        if !line.forward_line() {
            break;
        }
    }
    None
}

impl Anchor {
    /// The anchor's place in `buffer`: the same occurrence when the text
    /// has as many, otherwise the one nearest the same share of the text.
    pub(super) fn find(&self, buffer: &gtk::TextBuffer) -> Option<gtk::TextIter> {
        let found = matches(buffer, &self.snippet);
        if found.len() as u32 == self.total {
            return found.get(self.ordinal as usize).copied();
        }
        let length = f64::from(buffer.char_count().max(1));
        let nearest = |found: Vec<gtk::TextIter>| {
            found.into_iter().min_by(|a, b| {
                let distance = |iter: &gtk::TextIter| (f64::from(iter.offset()) / length - self.fraction).abs();
                distance(a).total_cmp(&distance(b))
            })
        };
        if !found.is_empty() {
            return nearest(found);
        }
        // Markup splits the phrase in the other view (`the **modulation
        // index**`): the longest run of its words that is there, near the
        // same share of the text.
        sub_phrases(&self.snippet).find_map(|phrase| {
            let found = matches(buffer, &phrase);
            (!found.is_empty()).then(|| nearest(found)).flatten()
        })
    }

    /// Show the anchor at the top of `view` again: at the same depth into its
    /// line when `keep_offset` (the same page re-laid out), else its line at
    /// the top (another mode, other line heights).
    pub(super) fn restore(&self, view: &gtk::TextView, keep_offset: bool) -> bool {
        let Some(at) = self.find(&view.buffer()) else {
            return false;
        };
        let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() else {
            return false;
        };
        reader.jump_keeping(&at, if keep_offset { self.below } else { 0 });
        true
    }

    /// Whether the anchor's text is on screen in `view`.
    fn shown_in(&self, view: &gtk::TextView) -> bool {
        let Some(at) = self.find(&view.buffer()) else { return false };
        let line = view.iter_location(&at);
        let visible = view.visible_rect();
        line.y() + line.height() > visible.y() && line.y() < visible.y() + visible.height()
    }

    pub(super) fn describe(&self) -> String {
        format!("{:?}#{}/{}", self.snippet, self.ordinal, self.total)
    }
}


fn record_position(document: &DocumentWindow) {
    let view = visible_view(document);
    if !view.is_mapped() || view.buffer().char_count() == 0 {
        return;
    }
    let anchor = reading_anchor(view).filter(|_| view.visible_rect().y() > 24);
    if let Some(scroll) = view.vadjustment() {
        // The settled place, for a resize or re-render that moves the text
        // under an unmoved scrollbar.
        document.settled_anchor.replace(anchor.clone().map(|anchor| (anchor, view.clone(), scroll.value())));
    }
    if document.untitled.get() || !restores_positions() {
        return;
    }
    let uri = document.file.uri().to_string();
    let mut entries = positions();
    entries.retain(|(known, _, _)| *known != uri);
    // The very top needs no anchor.
    if let Some(anchor) = anchor {
        entries.push((uri, anchor.snippet, anchor.ordinal));
    }
    let excess = entries.len().saturating_sub(POSITION_LIMIT);
    entries.drain(..excess);
    POSITIONS.with(|slot| *slot.borrow_mut() = Some(entries));
}

/// Where `view` is read: the place recorded when its scrolling settled, if
/// it has not scrolled since (its text may have moved under it: a resize,
/// a new theme), else the prose at its top now.
pub(super) fn reading_place(document: &DocumentWindow, view: &gtk::TextView) -> Option<Anchor> {
    let settled = document.settled_anchor.borrow().clone();
    if let (Some((anchor, at, value)), Some(scroll)) = (settled, view.vadjustment()) {
        if at == *view && (scroll.value() - value).abs() < 1.0 {
            return Some(anchor);
        }
    }
    reading_anchor(view).filter(|_| view.visible_rect().y() > 24)
}

/// The reading view was resized: keep the place it was read at, unless
/// a jump is already holding one or the reader has scrolled since.
pub(super) fn keep_place_on_resize(document: &DocumentWindow, view: &gtk::TextView) {
    let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() else { return };
    if reader.jump_held() {
        return;
    }
    let settled = document.settled_anchor.borrow().clone();
    if let (Some((anchor, at, value)), Some(scroll)) = (settled, view.vadjustment()) {
        if at == *view && (scroll.value() - value).abs() < 1.0 {
            anchor.restore(view, true);
        }
    }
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
    let anchor = scrolled.then(|| reading_place(document, left)).flatten();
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
    let placed = Cell::new(None::<u32>);
    document.toolbar.add_tick_callback(move |_, _| {
        let Some(document) = target.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let view = visible_view(&document);
        frames.set(frames.get() + 1);
        // Live and Read hold their page back (transparent) until the first
        // projection or formulas land: anchor in that settled text.
        // Nor while Live is rewriting its text: GTK's line layouts are in flux.
        let settling = document.projection.get().is_some_and(|projection| projection.settling());
        if !view.is_mapped()
            || view.buffer().char_count() == 0
            || (view.opacity() < 1.0 && frames.get() < 60)
            || (settling && frames.get() < 120)
        {
            return if frames.get() < 240 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break };
        }
        let Some(anchor) = anchor.as_ref() else {
            if let (Some(fraction), Some(scroll)) = (fraction, view.vadjustment()) {
                scroll.set_value(fraction * (scroll.upper() - scroll.page_size()).max(0.0));
            }
            return glib::ControlFlow::Break;
        };
        let reader = view.downcast_ref::<crate::decorations::ReaderView>();
        match placed.get() {
            None => {
                if !anchor.restore(view, false) {
                    if let (Some(fraction), Some(scroll)) = (fraction, view.vadjustment()) {
                        scroll.set_value(fraction * (scroll.upper() - scroll.page_size()).max(0.0));
                    }
                    return glib::ControlFlow::Break;
                }
                placed.set(Some(frames.get()));
            }
            // Live rebuilds its text after it is shown, and a caret scroll
            // can follow: put the place back while it settles, unless the
            // reader has scrolled away themselves.
            Some(first) if frames.get() < first + 90 => {
                if reader.is_some_and(|reader| reader.jump_cancelled()) {
                    return glib::ControlFlow::Break;
                }
                if frames.get() % 6 == 0 && !anchor.shown_in(view) {
                    anchor.restore(view, false);
                }
            }
            Some(_) => return glib::ControlFlow::Break,
        }
        glib::ControlFlow::Continue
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

/// `SUPERMD_DEBUG_SCROLL=1`: log the reading position (the prose at the
/// top of the active note and how far into its line the viewport starts)
/// whenever it changes, to catch jumps on resize, fullscreen, theme and
/// mode changes. Polls four times a second only in that mode.
pub(super) fn debug_positions() {
    if !std::env::var_os("SUPERMD_DEBUG_SCROLL").is_some_and(|value| value != "0") {
        return;
    }
    let last = RefCell::new(String::new());
    let started = std::time::Instant::now();
    glib::timeout_add_local(Duration::from_millis(250), move || {
        let Some(tab) = crate::tabs::agent_tabs().into_iter().find(|tab| tab.active) else {
            return glib::ControlFlow::Continue;
        };
        let document = &tab.document;
        let view = visible_view(document);
        if !view.is_mapped() {
            return glib::ControlFlow::Continue;
        }
        let top = view.visible_rect().y();
        let (line, line_top) = view.line_at_y(top);
        let anchor = reading_anchor(view).map(|anchor| anchor.describe()).unwrap_or_default();
        let entry = format!("{:?} line {} +{}px {}", document.mode.get(), line.line(), top - line_top, anchor);
        if *last.borrow() != entry {
            eprintln!("position {:>7.2}s {} y={}", started.elapsed().as_secs_f64(), entry, top);
            last.replace(entry);
        }
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::plain_words;

    #[test]
    fn anchors_use_words_that_read_the_same_in_source_and_page() {
        // A bullet and a formula placeholder around prose.
        assert_eq!(
            plain_words("◦\u{2002}Unmodulated audio at f = 10\\text{ kHz}: \\lambda", true).as_deref(),
            Some("Unmodulated audio at")
        );
        // Markup after a colon and space does not cut the next word.
        assert_eq!(plain_words("Unit I: Signals and Systems", true).as_deref(), Some("Signals and Systems"));
        // **bold** inside a sentence: the longest plain stretch wins.
        assert_eq!(
            plain_words("A **signal** is any physical quantity that varies", true).as_deref(),
            Some("is any physical quantity that varies")
        );
        assert_eq!(plain_words("x = 1", true), None);
    }

    #[test]
    fn a_phrase_split_by_markup_falls_back_to_its_longest_word_runs() {
        let runs: Vec<_> = super::sub_phrases("where the modulation index").collect();
        // The longest runs first: three of the four words.
        assert!(runs.iter().take(2).all(|run| run.split(' ').count() == 3 && run.contains("modulation")));
        // Two-word runs: the distinctive one before the common one.
        let pairs: Vec<_> = runs.iter().filter(|run| run.split(' ').count() == 2).collect();
        assert_eq!(pairs.first().map(|run| run.as_str()), Some("modulation index"));
        assert!(!runs.contains(&"where the".to_owned()));
    }
}
