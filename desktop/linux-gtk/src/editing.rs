//! Obsidian-style writing in Source and Live: formatting shortcuts,
//! auto-pairing, smart lists, link and media paste, image drop, the `/`
//! insert menu and `[[` note completion. Edits go through the view's own
//! buffer (Live mirrors them into the Markdown), so undo and redo keep
//! working. The text logic lives in `smd_document::editing`.
use crate::{i18n::{n_, tr}, DocumentWindow, Mode};
use gtk::{gdk, gio, glib, prelude::*};
use smd_document::editing as edit;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

/// `[Writing]` switches read once and kept: (auto-pairing, YouTube cards,
/// Split scroll sync, web previews).
static FLAGS: std::sync::Mutex<Option<(bool, bool, bool, bool)>> = std::sync::Mutex::new(None);

fn flags() -> (bool, bool, bool, bool) {
    *FLAGS.lock().unwrap().get_or_insert_with(|| {
        let file = glib::KeyFile::new();
        let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
        let read = |key, default| file.boolean("Writing", key).unwrap_or(default);
        (read("AutoPair", true), read("YouTubeCards", true), read("SplitScrollSync", true), read("LoadWebPreviews", true))
    })
}

/// Turn a `[Writing]` switch on or off (`AutoPair`, `YouTubeCards`,
/// `SplitScrollSync`, `LoadWebPreviews`).
pub(super) fn set_flag(key: &'static str, on: bool) {
    crate::fonts::update_settings(|file| file.set_boolean("Writing", key, on));
    FLAGS.lock().unwrap().take();
}

pub(super) fn auto_pair() -> bool {
    flags().0
}

/// Pasted YouTube links become thumbnail cards, and cards load their
/// thumbnails (a request to YouTube); off, they stay plain links.
pub(super) fn youtube_cards() -> bool {
    flags().1
}

/// YouTube cards fetch their thumbnails from YouTube (the only request a
/// note makes); off, they show a placeholder and nothing is fetched.
pub(super) fn web_previews() -> bool {
    flags().3
}

/// Split view scrolls the source and the reader together.
pub(super) fn split_scroll_sync() -> bool {
    flags().2
}

#[derive(Clone, Copy, PartialEq)]
enum MenuKind {
    Wiki,
    Slash,
}

#[derive(Clone)]
enum Choice {
    /// Snippet text; `‸` marks where the caret goes.
    Snippet(String),
    /// A note link target (`[[target]]`).
    Note(String),
    /// Run a note action (`note.insert-media`).
    Action(&'static str),
    /// Link a note that does not exist yet, creating it beside this one.
    Create(String),
}

struct CaretMenu {
    popover: gtk::Popover,
    list: gtk::ListBox,
    /// Start of the query (after `[[`, or at the `/`).
    anchor: gtk::TextMark,
    kind: MenuKind,
    rows: RefCell<Vec<Choice>>,
}

#[derive(Default)]
pub(super) struct Editing {
    menu: RefCell<Option<CaretMenu>>,
    /// Workspace notes for `[[` completion, relative to the root.
    notes: RefCell<Option<Rc<Vec<String>>>>,
    loading: Cell<bool>,
}

pub(super) fn attach(document: &Rc<DocumentWindow>) -> Rc<Editing> {
    let state = Rc::new(Editing::default());
    let view = &document.editor;
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (weak, menu_state) = (Rc::downgrade(document), state.clone());
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let Some(document) = weak.upgrade() else { return glib::Propagation::Proceed };
        if document.mode.get() == Mode::Read || !document.editor.is_editable() {
            return glib::Propagation::Proceed;
        }
        if menu_key(&document, &menu_state, key) || on_key(&document, &menu_state, key, modifiers) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    view.add_controller(keys);
    // Paste: links, YouTube cards, rich text and images.
    let weak = Rc::downgrade(document);
    view.connect_paste_clipboard(move |view| {
        if let Some(document) = weak.upgrade() {
            view.stop_signal_emission_by_name("paste-clipboard");
            paste(&document, false);
        }
    });
    // Image files dropped from a file manager.
    let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let weak = Rc::downgrade(document);
    drop.connect_drop(move |_, value, x, y| {
        let (Some(document), Ok(files)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
        if document.mode.get() == Mode::Read {
            return false;
        }
        let view = &document.editor;
        // A drop below the last line or in a side margin lands at the
        // nearest place in the text.
        if let Some(iter) = crate::links::drop_position(view, x, y) {
            view.buffer().place_cursor(&iter);
        }
        insert_files(&document, files.files());
        true
    });
    view.add_controller(drop);
    // A click elsewhere or leaving the note closes the caret menu.
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = Rc::downgrade(&state);
    click.connect_pressed(move |_, _, _, _| {
        if let Some(state) = target.upgrade() {
            close_menu(&state);
        }
    });
    view.add_controller(click);
    let focus = gtk::EventControllerFocus::new();
    let target = Rc::downgrade(&state);
    focus.connect_leave(move |_| {
        if let Some(state) = target.upgrade() {
            close_menu(&state);
        }
    });
    view.add_controller(focus);
    state
}

fn buffer_of(document: &DocumentWindow) -> gtk::TextBuffer {
    document.editor.buffer()
}

fn slice(buffer: &gtk::TextBuffer, from: i32, to: i32) -> String {
    buffer.slice(&buffer.iter_at_offset(from), &buffer.iter_at_offset(to), true).to_string()
}

/// The offsets of the lines holding `from..to`.
fn line_span(buffer: &gtk::TextBuffer, from: i32, to: i32) -> (i32, i32) {
    let mut start = buffer.iter_at_offset(from);
    start.set_line_offset(0);
    let mut end = buffer.iter_at_offset(to);
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    (start.offset(), end.offset())
}

/// The text before the caret and up to the end of the line after the
/// caret's, as the shared auto-pairing reads them.
fn pair_context(buffer: &gtk::TextBuffer, caret: i32) -> (String, String) {
    let mut end = buffer.iter_at_offset(caret);
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    if end.forward_line() && !end.ends_line() {
        end.forward_to_line_end();
    }
    (slice(buffer, 0, caret), slice(buffer, caret, end.offset()))
}

fn char_at(buffer: &gtk::TextBuffer, offset: i32) -> Option<char> {
    (offset >= 0 && offset < buffer.char_count()).then(|| buffer.iter_at_offset(offset).char())
}

/// Turn `old` (the text at `base`) into `new` with the fewest buffer edits:
/// markers added or removed around kept text stay separate inserts and
/// deletes, so a formula or image inside the selection is never rewritten.
fn apply(buffer: &gtk::TextBuffer, base: i32, old: &str, new: &str, select: (usize, usize)) {
    buffer.begin_user_action();
    let len = |text: &str| text.chars().count() as i32;
    if let Some(at) = new.find(old).filter(|_| !old.is_empty()) {
        let (head, tail) = (&new[..at], &new[at + old.len()..]);
        buffer.insert(&mut buffer.iter_at_offset(base + len(old)), tail);
        buffer.insert(&mut buffer.iter_at_offset(base), head);
    } else if let Some(at) = old.find(new).filter(|_| !new.is_empty()) {
        let (head, tail) = (len(&old[..at]), len(&old[at + new.len()..]));
        let end = base + len(old);
        buffer.delete(&mut buffer.iter_at_offset(end - tail), &mut buffer.iter_at_offset(end));
        buffer.delete(&mut buffer.iter_at_offset(base), &mut buffer.iter_at_offset(base + head));
    } else {
        let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
        let (from, to) = (base + prefix as i32, base + (a.len() - suffix) as i32);
        if from < to {
            buffer.delete(&mut buffer.iter_at_offset(from), &mut buffer.iter_at_offset(to));
        }
        let middle: String = b[prefix..b.len() - suffix].iter().collect();
        buffer.insert(&mut buffer.iter_at_offset(from), &middle);
    }
    buffer.end_user_action();
    buffer.select_range(
        &buffer.iter_at_offset(base + select.0 as i32),
        &buffer.iter_at_offset(base + select.1 as i32),
    );
}

fn apply_edit(buffer: &gtk::TextBuffer, base: i32, context: &str, change: edit::Edit) {
    let chars: Vec<char> = context.chars().collect();
    let old: String = chars[change.start..change.end].iter().collect();
    let shift = change.start;
    apply(
        buffer,
        base + shift as i32,
        &old,
        &change.text,
        (change.select.0 - shift, change.select.1 - shift),
    );
}

/// Wrap or unwrap the selection (or word at the caret) in `marker`.
fn toggle(document: &DocumentWindow, marker: &str) {
    let buffer = buffer_of(document);
    let (from, to) = selection(&buffer);
    let (start, end) = line_span(&buffer, from, to);
    let context = slice(&buffer, start, end);
    let change = if marker == "[]()" {
        edit::make_link(&context, (from - start) as usize, (to - start) as usize)
    } else {
        edit::toggle_inline(&context, (from - start) as usize, (to - start) as usize, marker)
    };
    apply_edit(&buffer, start, &context, change);
    scroll_to_caret(document);
}

fn selection(buffer: &gtk::TextBuffer) -> (i32, i32) {
    buffer
        .selection_bounds()
        .map_or_else(|| (buffer.cursor_position(), buffer.cursor_position()), |(a, b)| (a.offset(), b.offset()))
}

/// Rewrite each line of the selection with `change`.
fn per_line(document: &DocumentWindow, change: impl Fn(&str) -> String) {
    let buffer = buffer_of(document);
    let (from, to) = selection(&buffer);
    let (start, end) = line_span(&buffer, from, to);
    let old = slice(&buffer, start, end);
    let new: Vec<String> = old.split('\n').map(&change).collect();
    let new = new.join("\n");
    let caret = (to - start) as usize + new.chars().count();
    let caret = caret.saturating_sub(old.chars().count());
    let select = if from == to { (caret, caret) } else { (0, new.chars().count()) };
    apply(&buffer, start, &old, &new, select);
}

/// Ctrl+1…6 from the tab-number accelerators while writing.
pub(super) fn heading(document: &DocumentWindow, level: usize) -> bool {
    if document.mode.get() == Mode::Read || !document.editor.has_focus() {
        return false;
    }
    per_line(document, |line| edit::set_heading(line, level));
    true
}

fn scroll_to_caret(document: &DocumentWindow) {
    document.editor.scroll_mark_onscreen(&buffer_of(document).get_insert());
}

fn on_key(document: &Rc<DocumentWindow>, state: &Rc<Editing>, key: gdk::Key, modifiers: gdk::ModifierType) -> bool {
    use gdk::ModifierType as M;
    let modifiers = modifiers & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK | M::SUPER_MASK);
    let buffer = buffer_of(document);
    let control = modifiers.contains(M::CONTROL_MASK) && !modifiers.intersects(M::ALT_MASK | M::SUPER_MASK);
    let shift = modifiers.contains(M::SHIFT_MASK);
    if control {
        let key = key.to_lower();
        match (key, shift) {
            (gdk::Key::b, false) => toggle(document, "**"),
            (gdk::Key::i, false) => toggle(document, "*"),
            (gdk::Key::e, false) => toggle(document, "`"),
            (gdk::Key::k, false) => toggle(document, "[]()"),
            (gdk::Key::x, true) => toggle(document, "~~"),
            (gdk::Key::m, true) => toggle(document, "$"),
            (gdk::Key::v, true) => paste(document, true),
            (gdk::Key::Return | gdk::Key::KP_Enter, false) => {
                // Ctrl+Enter on a link follows it (the reader's binding).
                let caret = buffer.iter_at_offset(buffer.cursor_position());
                if crate::links::href_at(&caret).is_some() {
                    return false;
                }
                if let Some(href) = crate::link_preview::editor_href(document, &caret) {
                    crate::links::activate(&document.editor, &href);
                    return true;
                }
                per_line(document, edit::toggle_task);
            }
            _ => return false,
        }
        return true;
    }
    if modifiers.intersects(M::CONTROL_MASK | M::ALT_MASK | M::SUPER_MASK) {
        return false;
    }
    let caret = buffer.cursor_position();
    let selected = buffer.has_selection();
    match key {
        gdk::Key::Return | gdk::Key::KP_Enter if !selected && !shift => {
            let (start, end) = line_span(&buffer, caret, caret);
            let line = slice(&buffer, start, end);
            match edit::enter(&line, (caret - start) as usize) {
                edit::Enter::Insert(text) => {
                    buffer.begin_user_action();
                    buffer.insert_at_cursor(&text);
                    buffer.end_user_action();
                }
                edit::Enter::Replace { len, with } => {
                    let old: String = line.chars().take(len).collect();
                    let caret = with.chars().count();
                    apply(&buffer, start, &old, &with, (caret, caret));
                }
                edit::Enter::Default => return false,
            }
            scroll_to_caret(document);
            true
        }
        gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab => {
            let outdent = shift || key == gdk::Key::ISO_Left_Tab;
            let (from, to) = selection(&buffer);
            // A selection ending at column zero excludes that last line.
            let last = if from < to && buffer.iter_at_offset(to).starts_line() { to - 1 } else { to };
            let (start, end) = line_span(&buffer, from, last);
            let lines = slice(&buffer, start, end);
            let after = slice(&buffer, end, buffer.char_count());
            let select = ((from - start) as usize, (to.min(end) - start) as usize);
            let Some(change) = edit::indent_lines(&slice(&buffer, 0, start), &lines, &after, select, outdent) else {
                return false;
            };
            let old = slice(&buffer, start, start + change.end as i32);
            if old != change.text {
                apply(&buffer, start, &old, &change.text, change.select);
                scroll_to_caret(document);
            }
            true
        }
        gdk::Key::BackSpace if !selected => {
            let (start, end) = line_span(&buffer, caret, caret);
            let line = slice(&buffer, start, end);
            if let Some(count) = edit::backspace_marker(&line, (caret - start) as usize) {
                let old = slice(&buffer, caret - count as i32, caret);
                apply(&buffer, caret - count as i32, &old, "", (0, 0));
                return true;
            }
            // Delete an empty auto-paired pair at once.
            if !auto_pair() {
                return false;
            }
            let (before, after) = pair_context(&buffer, caret);
            if let Some((back, forward)) = edit::backspace_pair(&before, &after) {
                let (from, to) = (caret - back as i32, caret + forward as i32);
                apply(&buffer, from, &slice(&buffer, from, to), "", (0, 0));
                return true;
            }
            false
        }
        _ => {
            let Some(typed) = key.to_unicode().filter(|c| !c.is_control()) else { return false };
            typed_char(document, state, typed)
        }
    }
}

fn typed_char(document: &Rc<DocumentWindow>, state: &Rc<Editing>, typed: char) -> bool {
    let buffer = buffer_of(document);
    let caret = buffer.cursor_position();
    let pairing = auto_pair();
    if let Some((from, to)) = buffer.selection_bounds().map(|(a, b)| (a.offset(), b.offset())).filter(|_| pairing) {
        // Typing an opener over a selection wraps it ("**" by typing * twice).
        let Some(close) = edit::pair(typed) else { return false };
        let inner = slice(&buffer, from, to);
        let length = inner.chars().count();
        apply(&buffer, from, &inner, &format!("{typed}{inner}{close}"), (1, 1 + length));
        return true;
    }
    let before = char_at(&buffer, caret - 1);
    if pairing && (edit::pair(typed).is_some() || ")]}".contains(typed)) {
        let (text_before, text_after) = pair_context(&buffer, caret);
        if let Some(change) = edit::type_pair(typed, &text_before, &text_after) {
            let from = caret - change.delete_before as i32;
            let to = caret + change.delete_after as i32;
            let old = slice(&buffer, from, to);
            let caret_at = change.caret;
            apply(&buffer, from, &old, &change.insert, (caret_at, caret_at));
            if typed == '[' && before == Some('[') {
                open_menu(document, state, MenuKind::Wiki, from + caret_at as i32);
            }
            return true;
        }
    }
    if typed == '/' && before.is_none_or(char::is_whitespace) {
        let weak = Rc::downgrade(document);
        let state = Rc::downgrade(state);
        // After GTK inserts the slash.
        glib::idle_add_local_once(move || {
            if let (Some(document), Some(state)) = (weak.upgrade(), state.upgrade()) {
                let buffer = buffer_of(&document);
                if char_at(&buffer, caret) == Some('/') {
                    open_menu(&document, &state, MenuKind::Slash, caret);
                }
            }
        });
    } else if state.menu.borrow().is_some() {
        let weak = Rc::downgrade(document);
        let state = Rc::downgrade(state);
        glib::idle_add_local_once(move || {
            if let (Some(document), Some(state)) = (weak.upgrade(), state.upgrade()) {
                refresh_menu(&document, &state);
            }
        });
    }
    false
}

// ---- Caret menus: `/` insert and `[[` notes ----

const SLASH: &[(&str, &str)] = &[
    (n_("Heading 1"), "# ‸"),
    (n_("Heading 2"), "## ‸"),
    (n_("Heading 3"), "### ‸"),
    (n_("Bulleted list"), "- ‸"),
    (n_("Numbered list"), "1. ‸"),
    (n_("Task"), "- [ ] ‸"),
    (n_("Quote"), "> ‸"),
    (n_("Callout"), "> [!note] ‸\n> "),
    (n_("Code block"), "```\n‸\n```"),
    (n_("Maths block"), "$$\n‸\n$$"),
    (n_("Table"), "| Column | Column |\n| --- | --- |\n| ‸ | |"),
    (n_("Divider"), "---\n‸"),
    (n_("Insert image or file…"), ""),
    (n_("Link to note"), "[[‸]]"),
];

fn open_menu(document: &Rc<DocumentWindow>, state: &Rc<Editing>, kind: MenuKind, at: i32) {
    close_menu(state);
    let buffer = buffer_of(document);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Browse);
    list.add_css_class("caret-menu");
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(320)
        .child(&list)
        .build();
    scroll.set_size_request(320, -1);
    let popover = gtk::Popover::builder()
        .autohide(false)
        .has_arrow(false)
        .can_focus(false)
        .position(gtk::PositionType::Bottom)
        .halign(gtk::Align::Start)
        .child(&scroll)
        .build();
    popover.add_css_class("caret-popover");
    crate::glass::frost(&popover, 17.0, "surface-low");
    popover.set_parent(&document.editor);
    let (weak, target) = (Rc::downgrade(document), Rc::downgrade(state));
    list.connect_row_activated(move |_, row| {
        if let (Some(document), Some(state)) = (weak.upgrade(), target.upgrade()) {
            accept(&document, &state, row.index());
        }
    });
    state.menu.replace(Some(CaretMenu {
        popover,
        list,
        anchor: buffer.create_mark(None, &buffer.iter_at_offset(at), true),
        kind,
        rows: RefCell::new(Vec::new()),
    }));
    if kind == MenuKind::Wiki && state.notes.borrow().is_none() && !state.loading.replace(true) {
        load_notes(document, state);
    }
    refresh_menu(document, state);
}

fn close_menu(state: &Editing) {
    if let Some(menu) = state.menu.take() {
        menu.popover.popdown();
        menu.popover.unparent();
        if !menu.anchor.is_deleted() {
            if let Some(buffer) = menu.anchor.buffer() {
                buffer.delete_mark(&menu.anchor);
            }
        }
    }
}

fn workspace_root(document: &DocumentWindow) -> Option<PathBuf> {
    document
        .workspace_location
        .borrow()
        .as_ref()
        .and_then(|location| location.root.path())
        .or_else(|| document.file.parent().and_then(|folder| folder.path()))
}

fn load_notes(document: &Rc<DocumentWindow>, state: &Rc<Editing>) {
    let Some(root) = workspace_root(document) else { return };
    let (weak, target) = (Rc::downgrade(document), Rc::downgrade(state));
    glib::spawn_future_local(async move {
        let notes = gio::spawn_blocking(move || {
            crate::links::note_index(&root)
                .iter()
                .filter_map(|path| path.strip_prefix(&root).ok().map(|path| path.to_string_lossy().into_owned()))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        if let (Some(document), Some(state)) = (weak.upgrade(), target.upgrade()) {
            state.loading.set(false);
            state.notes.replace(Some(Rc::new(notes)));
            refresh_menu(&document, &state);
        }
    });
}

/// How a note is named in `[[…]]`: its file name without the extension,
/// or its path when another note shares the name.
fn link_name(path: &str, all: &[String]) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.strip_suffix(".md").unwrap_or(file).to_owned();
    let key = edit::note_key(file);
    if all.iter().filter(|other| edit::note_key(other) == key).count() > 1 {
        path.strip_suffix(".md").unwrap_or(path).to_owned()
    } else {
        stem
    }
}

fn headings_of(path: &std::path::Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let text = match smd_portable::Note::decode(bytes, extension) {
        Ok(smd_portable::Note::Markdown { text, .. }) => text,
        Ok(smd_portable::Note::Portable { document, .. }) => document.markdown,
        Err(_) => return Vec::new(),
    };
    smd_document::rich_presentation(&text)
        .into_iter()
        .filter(|block| block.heading_source.is_some())
        .map(|block| block.runs.iter().map(|run| run.text.as_str()).collect::<String>())
        .collect()
}

fn refresh_menu(document: &Rc<DocumentWindow>, state: &Rc<Editing>) {
    if !fill_menu(document, state) {
        close_menu(state);
    }
}

/// Rebuild the open menu's rows for the query; false when it should close.
fn fill_menu(document: &Rc<DocumentWindow>, state: &Rc<Editing>) -> bool {
    let guard = state.menu.borrow();
    let Some(menu) = guard.as_ref() else { return true };
    let buffer = buffer_of(document);
    if menu.anchor.is_deleted() || menu.anchor.buffer().as_ref() != Some(&buffer) {
        return false;
    }
    let start = buffer.iter_at_mark(&menu.anchor).offset();
    let caret = buffer.cursor_position();
    let query = if caret >= start { slice(&buffer, start, caret) } else { "\n".into() };
    let slash = menu.kind == MenuKind::Slash;
    let query = if slash { query.strip_prefix('/').map(str::to_owned).unwrap_or_else(|| "\n".into()) } else { query };
    if query.contains(['\n', ']', '[']) || query.chars().count() > 80 || slash && query.contains(' ') {
        return false;
    }
    let mut rows: Vec<(i64, String, String, Choice)> = Vec::new();
    match menu.kind {
        MenuKind::Slash => {
            for (label, snippet) in SLASH {
                let title = tr(label).to_string();
                if let Some(score) = edit::fuzzy_score(&query, &title) {
                    let choice = match *snippet {
                        "" => Choice::Action("note.insert-media"),
                        text => Choice::Snippet(text.into()),
                    };
                    rows.push((score, title, String::new(), choice));
                }
            }
            if !query.is_empty() {
                rows.sort_by_key(|row| -row.0);
            }
        }
        MenuKind::Wiki => {
            let notes = state.notes.borrow().clone().unwrap_or_default();
            if let Some((note, heading)) = query.split_once('#') {
                let all = notes.as_slice();
                let path = notes
                    .iter()
                    .find(|path| link_name(path, all) == note || edit::note_key(path) == edit::note_key(note))
                    .and_then(|path| workspace_root(document).map(|root| root.join(path)))
                    .or_else(|| note.is_empty().then(|| document.file.path()).flatten());
                for title in path.map(|path| headings_of(&path)).unwrap_or_default() {
                    if let Some(score) = edit::fuzzy_score(heading, &title) {
                        rows.push((score, title.clone(), String::new(), Choice::Note(format!("{note}#{title}"))));
                    }
                }
            } else {
                let typed = query.trim();
                if !typed.is_empty()
                    && !state.loading.get()
                    && !notes.iter().any(|path| edit::note_key(path) == edit::note_key(typed))
                    && document.file.path().is_some_and(|own| crate::links::new_note_path(&own, typed).is_some())
                {
                    let title = trf!("Create note “{name}”", name = typed);
                    rows.push((i64::MIN, title, String::new(), Choice::Create(typed.to_owned())));
                }
                let own = document.file.path();
                let root = workspace_root(document);
                for path in notes.iter() {
                    if own.as_ref().zip(root.as_ref()).is_some_and(|(own, root)| own == &root.join(path)) {
                        continue;
                    }
                    let name = link_name(path, &notes);
                    if let Some(score) = edit::fuzzy_score(&query, &name) {
                        let folder = path.rsplit_once('/').map_or(String::new(), |(folder, _)| folder.to_owned());
                        rows.push((score, name.clone(), folder, Choice::Note(name)));
                    }
                }
            }
            // The "Create note" row (scored lowest) stays last.
            rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
        }
    }
    rows.truncate(40);
    while let Some(child) = menu.list.first_child() {
        menu.list.remove(&child);
    }
    if rows.is_empty() {
        let text = if state.loading.get() {
            tr("Finding notes…")
        } else if menu.kind == MenuKind::Wiki && query.contains('#') {
            tr("No matching headings")
        } else if menu.kind == MenuKind::Wiki {
            tr("No matching notes. Finish typing to link a new note.")
        } else {
            tr("No matching blocks")
        };
        let label = gtk::Label::builder().label(text).xalign(0.0).css_classes(["caret-menu-empty"]).build();
        menu.list.append(&label);
    }
    for (_, title, detail, _) in &rows {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.add_css_class("caret-menu-row");
        row.append(
            &gtk::Label::builder()
                .label(title)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        );
        if !detail.is_empty() {
            row.append(
                &gtk::Label::builder()
                    .label(detail)
                    .css_classes(["caret-menu-detail"])
                    .ellipsize(gtk::pango::EllipsizeMode::Start)
                    .max_width_chars(22)
                    .build(),
            );
        }
        menu.list.append(&row);
    }
    if let Some(first) = menu.list.row_at_index(0).filter(|_| !rows.is_empty()) {
        menu.list.select_row(Some(&first));
    }
    menu.rows.replace(rows.into_iter().map(|row| row.3).collect());
    // Point at the caret.
    let iter = buffer.iter_at_offset(start);
    let location = document.editor.iter_location(&iter);
    let (x, y) = document.editor.buffer_to_window_coords(gtk::TextWindowType::Widget, location.x(), location.y());
    menu.popover.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, location.height())));
    menu.popover.popup();    true
}

/// Arrow keys, Enter, Tab and Escape while a caret menu is open.
fn menu_key(document: &Rc<DocumentWindow>, state: &Rc<Editing>, key: gdk::Key) -> bool {
    let (list, count) = {
        let menu = state.menu.borrow();
        let Some(menu) = menu.as_ref() else { return false };
        let count = menu.rows.borrow().len() as i32;
        (menu.list.clone(), count)
    };
    let selected = list.selected_row().map_or(0, |row| row.index());
    match key {
        gdk::Key::Escape => close_menu(state),
        gdk::Key::Down | gdk::Key::Up if count > 0 => {
            let step = if key == gdk::Key::Down { 1 } else { count - 1 };
            if let Some(row) = list.row_at_index((selected + step) % count) {
                list.select_row(Some(&row));
                row.grab_focus();
                document.editor.grab_focus();
            }
        }
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab if count > 0 => accept(document, state, selected),
        _ => return false,
    }
    true
}

fn accept(document: &Rc<DocumentWindow>, state: &Rc<Editing>, index: i32) {
    let (choice, start, kind) = {
        let menu = state.menu.borrow();
        let Some(menu) = menu.as_ref() else { return };
        let Some(choice) = menu.rows.borrow().get(index.max(0) as usize).cloned() else { return };
        let buffer = buffer_of(document);
        (choice, buffer.iter_at_mark(&menu.anchor).offset(), menu.kind)
    };
    close_menu(state);
    let buffer = buffer_of(document);
    let caret = buffer.cursor_position();
    let old = slice(&buffer, start, caret);
    match choice {
        Choice::Note(target) => {
            let closed = slice(&buffer, caret, caret + 2) == "]]";
            let new = if closed { target } else { format!("{target}]]") };
            let end = new.chars().count() + if closed { 2 } else { 0 };
            apply(&buffer, start, &old, &new, (end, end));
            if kind == MenuKind::Wiki {
                document.editor.grab_focus();
            }
        }
        Choice::Snippet(snippet) => {
            let at = snippet.find('‸').map_or(snippet.chars().count(), |at| snippet[..at].chars().count());
            let text = snippet.replacen('‸', "", 1);
            apply(&buffer, start, &old, &text, (at, at));
            if text == "[[]]" {
                open_menu(document, state, MenuKind::Wiki, start + 2);
            }
        }
        Choice::Create(name) => {
            let created = document
                .file
                .path()
                .and_then(|own| crate::links::new_note_path(&own, &name))
                .map(|path| crate::links::create_note(&path).map(|_| path));
            match created {
                Some(Ok(path)) => {
                    let file = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                    document.notify(&trf!("Created {name}", name = file));
                    // Completion lists it from now on.
                    state.notes.replace(None);
                }
                Some(Err(error)) => document.notify(&trf!("Could not create the note. {error}", error = error)),
                None => {}
            }
            let closed = slice(&buffer, caret, caret + 2) == "]]";
            let new = if closed { name } else { format!("{name}]]") };
            let end = new.chars().count() + if closed { 2 } else { 0 };
            apply(&buffer, start, &old, &new, (end, end));
        }
        Choice::Action(name) => {
            apply(&buffer, start, &old, "", (0, 0));
            let _ = document.editor.activate_action(name, None);
        }
    }
    scroll_to_caret(document);
}

// ---- Paste ----

pub(super) fn paste(document: &Rc<DocumentWindow>, plain: bool) {
    let view = document.editor.clone();
    let clipboard = view.clipboard();
    let formats = clipboard.formats();
    let weak = Rc::downgrade(document);
    let has_text = formats.contain_mime_type("text/plain;charset=utf-8")
        || formats.contain_mime_type("text/plain")
        || formats.contains_type(glib::GString::static_type());
    let files = formats.contains_type(gdk::FileList::static_type());
    let image = formats.contains_type(gdk::Texture::static_type()) || formats.mime_types().iter().any(|mime| mime.starts_with("image/"));
    let html = formats.contain_mime_type("text/html") && !plain;
    glib::spawn_future_local(async move {
        let Some(document) = weak.upgrade() else { return };
        if files && !plain {
            if let Ok(value) = clipboard.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await {
                if let Ok(list) = value.get::<gdk::FileList>() {
                    let files = list.files();
                    if files.iter().all(|file| image_kind(&file.basename().unwrap_or_default().to_string_lossy()).is_some()) && !files.is_empty() {
                        insert_files(&document, files);
                        return;
                    }
                }
            }
        }
        if image && !has_text && !plain {
            // Keep a GIF's (or WebP's) own bytes; other images become PNG.
            for mime in ["image/gif", "image/webp", "image/png", "image/jpeg"] {
                if !clipboard.formats().contain_mime_type(mime) {
                    continue;
                }
                if let Some(bytes) = read_mime(&clipboard, mime).await {
                    let extension = mime.trim_start_matches("image/").replace("jpeg", "jpg");
                    insert_image_bytes(&document, &bytes, &extension, "pasted");
                    return;
                }
            }
            if let Ok(Some(texture)) = clipboard.read_texture_future().await {
                insert_image_bytes(&document, &texture.save_to_png_bytes(), "png", "pasted");
            }
            return;
        }
        let rich = if html { read_mime(&clipboard, "text/html").await } else { None };
        let text = clipboard.read_text_future().await.ok().flatten().map(|text| text.to_string());
        let buffer = buffer_of(&document);
        let (from, to) = selection(&buffer);
        let selected = slice(&buffer, from, to);
        let before = slice(&buffer, (from - 16_384).max(0), from);
        let insert = if plain {
            text.unwrap_or_default()
        } else if let Some(link) = text.as_deref().and_then(|text| edit::paste_text(text, &selected, &before, youtube_cards())) {
            link
        } else if let Some(markdown) = rich
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .filter(|_| !edit::in_code(&before))
            .map(|html| edit::html_to_markdown(&html))
            .filter(|markdown| !markdown.is_empty() && !text.as_deref().is_some_and(|text| text.trim() == markdown))
        {
            markdown
        } else if let Some(text) = text {
            if crate::fonts::ReadingFont::get().is_none_or(|font| font.latex_autofix()) {
                smd_document::repair::repair_pasted(&text, &before)
            } else {
                text
            }
        } else {
            return;
        };
        if insert.starts_with("[![YouTube video](") {
            // A card is a block of its own, like a picture.
            insert_block(&document, &insert);
            fetch_youtube_title(&document, insert);
            return;
        }
        buffer.begin_user_action();
        buffer.delete_selection(true, true);
        buffer.insert_interactive_at_cursor(&insert, true);
        buffer.end_user_action();
        scroll_to_caret(&document);
    });
}

async fn read_mime(clipboard: &gdk::Clipboard, mime: &str) -> Option<Vec<u8>> {
    let (stream, _) = clipboard.read_future(&[mime], glib::Priority::DEFAULT).await.ok()?;
    let output = gio::MemoryOutputStream::new_resizable();
    output
        .splice_future(
            &stream,
            gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
            glib::Priority::DEFAULT,
        )
        .await
        .ok()?;
    let bytes = output.steal_as_bytes();
    (bytes.len() <= smd_portable::MAX_IMAGE).then(|| bytes.to_vec())
}

/// Ask YouTube's oEmbed for the video's title and put it in the card, if
/// the card is still there unchanged. Offline, the generic title stays.
fn fetch_youtube_title(document: &Rc<DocumentWindow>, card: String) {
    let Some(url) = card.rsplit_once("](").map(|(_, url)| url.trim_end_matches(')').to_owned()) else { return };
    let endpoint = format!("https://www.youtube.com/oembed?format=json&url={}", glib::Uri::escape_string(&url, None, false));
    let weak = Rc::downgrade(document);
    glib::spawn_future_local(async move {
        let Some(body) = crate::remote::fetch(&endpoint, 64 * 1024).await else { return };
        let Some(title) = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|json| json.get("title")?.as_str().map(str::to_owned))
        else {
            return;
        };
        let (Some(document), Some(updated)) = (weak.upgrade(), edit::youtube_markdown(&url, &title)) else { return };
        let source = &document.source;
        let text = document.text();
        if let Some(at) = text.find(&card) {
            let from = text[..at].chars().count() as i32;
            let to = from + card.chars().count() as i32;
            source.begin_user_action();
            source.delete(&mut source.iter_at_offset(from), &mut source.iter_at_offset(to));
            source.insert(&mut source.iter_at_offset(from), &updated);
            source.end_user_action();
        }
    });
}

// ---- Images and files ----

fn image_kind(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let extension = lower.rsplit('.').next()?;
    smd_portable::asset_mime(extension).map(|_| match extension {
        "jpeg" => "jpg",
        "png" => "png",
        "jpg" => "jpg",
        "gif" => "gif",
        "webp" => "webp",
        "svg" => "svg",
        _ => "avif",
    })
}

pub(super) fn insert_files(document: &Rc<DocumentWindow>, files: Vec<gio::File>) {
    let mut links = Vec::new();
    for file in files.iter().take(24) {
        let Some(path) = file.path() else { continue };
        let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        match image_kind(&path.to_string_lossy()) {
            Some(extension) => {
                // Inside the note's folder: link in place; else copy beside the note.
                let inside = document.file.parent().and_then(|folder| folder.relative_path(file)).filter(|_| matches!(document.format, crate::note::Format::Markdown { .. }));
                let target = match inside {
                    Some(relative) => Some(link_target(&relative.to_string_lossy())),
                    None => crate::assets::read_image(&path).and_then(|bytes| store(document, &bytes, extension, &name)),
                };
                if let Some(target) = target {
                    links.push(format!("![{name}]({target})"));
                }
            }
            None => {
                let target = document
                    .file
                    .parent()
                    .and_then(|folder| folder.relative_path(file))
                    .unwrap_or(path.clone());
                let target = link_target(&target.to_string_lossy());
                if crate::workspace::is_note_path(&path) {
                    links.push(format!("[{name}]({target})"));
                } else {
                    links.push(format!("[{name}]({target})"));
                }
            }
        }
    }
    if !links.is_empty() {
        insert_block(document, &links.join("\n\n"));
    }
}

fn link_target(path: &str) -> String {
    let path = path.replace('\\', "/");
    if path.contains([' ', '(', ')', '<', '>']) { format!("<{path}>") } else { path }
}

pub(super) fn insert_image_bytes(document: &Rc<DocumentWindow>, bytes: &[u8], extension: &str, stem: &str) {
    if let Some(target) = store(document, bytes, extension, stem) {
        insert_block(document, &format!("![{}]({target})", tr("Image")));
    }
}

/// Keep image bytes with the note: in an `.smd` bundle's assets, or in an
/// `assets` folder beside a Markdown note. Returns the link target.
pub(super) fn store(document: &DocumentWindow, bytes: &[u8], extension: &str, stem: &str) -> Option<String> {
    smd_portable::asset_mime(extension)?;
    let stamp = glib::DateTime::now_local().and_then(|now| now.format("%Y%m%d-%H%M%S")).map_or_else(|_| "0".into(), |s| s.to_string());
    if bytes.len() > smd_portable::MAX_IMAGE {
        document.notify(tr("Images up to 25 MB can be added to a note."));
        return None;
    }
    if let crate::note::Format::Portable { .. } = document.format {
        let taken = document.format.assets();
        let mut name = edit::asset_file_name(stem, &stamp, extension);
        let mut count = 2;
        while taken.contains_key(&format!("assets/{name}")) {
            name = edit::asset_file_name(&format!("{stem}-{count}"), &stamp, extension);
            count += 1;
        }
        return match document.format.add_asset(&name, bytes) {
            Ok(key) => {
                // The bundle changed even if the text has not yet.
                document.saved.replace(String::new());
                key
            }
            Err(error) => {
                document.notify(&trf!("Could not save the image. {error}", error = error));
                None
            }
        };
    }
    // An Untitled note keeps its images beside its placeholder path in the
    // new-note folder (where Save offers to put it); saving it elsewhere
    // moves them along (`move_assets`).
    let folder = document.file.parent()?.path()?.join("assets");
    let mut name = edit::asset_file_name(stem, &stamp, extension);
    let mut count = 2;
    while folder.join(&name).exists() {
        name = edit::asset_file_name(&format!("{stem}-{count}"), &stamp, extension);
        count += 1;
    }
    match std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join(&name), bytes)) {
        Ok(()) => Some(format!("assets/{name}")),
        Err(error) => {
            document.notify(&trf!("Could not save the image. {error}", error = error));
            None
        }
    }
}

/// The pictures an Untitled note at `from` (its placeholder folder, the
/// new-note folder) holds there, read from its `text` so a note brought back
/// from drafts after a restart takes them along too. `others` are the texts
/// of the other open notes: a picture one of them, or a note kept in `from`,
/// still mentions is copied rather than moved.
pub(super) fn untitled_pictures(from: &std::path::Path, text: &str, others: &[String]) -> Vec<smd_document::held::HeldPicture> {
    let kept = smd_document::held::notes_in(from);
    let others: Vec<&str> = others.iter().chain(&kept).map(String::as_str).collect();
    smd_document::held::held_pictures(text, &others)
}

/// Move the pictures an Untitled note holds (`assets/…` under `from`, see
/// `untitled_pictures`) to the same relative paths under `to`, where the
/// note was first saved, so its links keep working; one still used
/// elsewhere is copied. One already there is left as it is.
pub(super) fn move_assets(from: &std::path::Path, to: &std::path::Path, held: &[smd_document::held::HeldPicture]) -> std::io::Result<()> {
    if from == to {
        return Ok(());
    }
    for picture in held {
        let (source, target) = (from.join(&picture.target), to.join(&picture.target));
        let file = std::fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_file());
        if !file || target.exists() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if picture.keep {
            std::fs::copy(&source, &target)?;
        } else if std::fs::rename(&source, &target).is_err() {
            std::fs::copy(&source, &target)?;
            std::fs::remove_file(&source)?;
        }
    }
    // The new-note folder's assets folder goes when nothing else is in it.
    let _ = std::fs::remove_dir(from.join("assets"));
    Ok(())
}

/// Put block Markdown (an image) at the caret on its own line, replacing a
/// selection. In Read mode it goes after the block in the middle of the view.
pub(super) fn insert_block(document: &Rc<DocumentWindow>, markdown: &str) {
    if document.mode.get() == Mode::Read {
        let source = &document.source;
        let at = document.block_after_view().unwrap_or_else(|| source.char_count());
        let mut iter = source.iter_at_offset(at);
        let before = slice(source, (at - 2).max(0), at);
        let mut text = String::new();
        if at > 0 && !before.ends_with("\n\n") {
            text.push_str(if before.ends_with('\n') { "\n" } else { "\n\n" });
        }
        text.push_str(markdown);
        text.push_str(if at < source.char_count() { "\n\n" } else { "\n" });
        source.begin_user_action();
        source.insert(&mut iter, &text);
        source.end_user_action();
        document.refresh_reader();
        document.notify(tr("Inserted below the paragraph in view."));
        return;
    }
    let buffer = buffer_of(document);
    buffer.begin_user_action();
    buffer.delete_selection(true, true);
    let caret = buffer.iter_at_mark(&buffer.get_insert());
    let at = caret.offset();
    // A blank line on each side keeps a picture its own paragraph.
    let before = slice(&buffer, (at - 2).max(0), at);
    let after = slice(&buffer, at, (at + 2).min(buffer.char_count()));
    let mut text = String::new();
    if at > 0 && !before.ends_with("\n\n") {
        text.push_str(if before.ends_with('\n') { "\n" } else { "\n\n" });
    }
    text.push_str(markdown);
    if !after.starts_with("\n\n") {
        text.push_str(if after.starts_with('\n') || at == buffer.char_count() { "\n" } else { "\n\n" });
    }
    buffer.insert_at_cursor(&text);
    buffer.end_user_action();
    scroll_to_caret(document);
}

#[cfg(test)]
mod tests {
    use smd_document::held::HeldPicture;

    fn held(target: &str, keep: bool) -> HeldPicture {
        HeldPicture { target: target.to_owned(), keep }
    }

    #[test]
    fn untitled_images_move_beside_the_saved_note() {
        let root = std::env::temp_dir().join(format!("reze-move-assets-{}", std::process::id()));
        let (from, to) = (root.join("new-notes"), root.join("course"));
        std::fs::create_dir_all(from.join("assets")).unwrap();
        std::fs::create_dir_all(to.join("assets")).unwrap();
        std::fs::write(from.join("assets/shot.png"), b"png").unwrap();
        std::fs::write(from.join("assets/kept.png"), b"new").unwrap();
        std::fs::write(to.join("assets/kept.png"), b"old").unwrap();
        let assets = [held("assets/shot.png", false), held("assets/kept.png", false), held("assets/gone.png", false)];
        super::move_assets(&from, &to, &assets).unwrap();
        assert_eq!(std::fs::read(to.join("assets/shot.png")).unwrap(), b"png");
        assert!(!from.join("assets/shot.png").exists());
        // A same-named image already beside the saved note is never replaced.
        assert_eq!(std::fs::read(to.join("assets/kept.png")).unwrap(), b"old");
        super::move_assets(&to, &to, &assets).unwrap();
        assert!(to.join("assets/shot.png").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// After a restart nothing remembers which pictures an Untitled note
    /// pasted: its first save reads them from the text it was restored with.
    #[test]
    fn a_restored_untitled_note_takes_its_pictures_on_first_save() {
        let root = std::env::temp_dir().join(format!("reze-restored-assets-{}", std::process::id()));
        let (from, to) = (root.join("Downloads"), root.join("course"));
        std::fs::create_dir_all(from.join("assets")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        for name in ["shot-1.png", "shared-2.png", "saved-3.png", "stray-4.png"] {
            std::fs::write(from.join("assets").join(name), name).unwrap();
        }
        // A note saved in the new-note folder uses one picture.
        std::fs::write(from.join("Lecture.md"), "![x](assets/saved-3.png)").unwrap();
        let restored = "# Draft\n\n![Image](assets/shot-1.png)\n\n![Image](assets/shared-2.png)\n\n![Image](assets/saved-3.png)\n";
        // Another open Untitled note still links one of them.
        let others = ["![Image](assets/shared-2.png)".to_owned()];
        let pictures = super::untitled_pictures(&from, restored, &others);
        super::move_assets(&from, &to, &pictures).unwrap();
        for name in ["shot-1.png", "shared-2.png", "saved-3.png"] {
            assert_eq!(std::fs::read(to.join("assets").join(name)).unwrap(), name.as_bytes(), "{name} beside the note");
        }
        // Moved when only this note used it; kept where others still link it.
        assert!(!from.join("assets/shot-1.png").exists());
        assert!(from.join("assets/shared-2.png").exists());
        assert!(from.join("assets/saved-3.png").exists());
        // A picture the note does not link never moves.
        assert!(from.join("assets/stray-4.png").exists());
        assert!(!to.join("assets/stray-4.png").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
