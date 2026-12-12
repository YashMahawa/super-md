use gtk::{gdk, gio, glib, prelude::*};
use crate::i18n::tr;
use std::{cell::{Cell, RefCell}, rc::Rc};

pub(super) fn bar(
    actions: &gio::SimpleActionGroup,
    open: &gtk::Button,
    editor: &gtk::TextView,
    preview: &gtk::TextView,
) -> gtk::Box {
    // The card holds the find line and, in Source, the replace line.
    let row = gtk::Box::new(gtk::Orientation::Vertical, 8);
    row.add_css_class("find-bar");
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    row.append(&line);
    // Qt's reading search: a floating card, centred, at most 960 px wide.
    row.set_valign(gtk::Align::Start);
    row.set_halign(gtk::Align::Center);
    row.set_margin_start(24);
    row.set_margin_end(24);
    row.set_margin_top(12);
    row.set_visible(false);
    let input = gtk::Entry::builder()
        .placeholder_text(tr("Find in this note"))
        .width_chars(40)
        .hexpand(true)
        .build();
    input.update_property(&[gtk::accessible::Property::Label(tr("Find in note"))]);
    line.append(&input);
    let status = gtk::Label::new(None);
    crate::glass::install(&status);
    status.add_css_class("find-status");
    line.append(&status);
    let previous = crate::chrome::action_button("smd-find-previous-symbolic", tr("Previous match (Shift+Enter)"));
    let next = crate::chrome::action_button("smd-find-next-symbolic", tr("Next match (Enter)"));
    for button in [&previous, &next] {
        button.add_css_class("find-option");
        line.append(button);
    }
    let [case, word, pattern] = [
        ("smd-match-case-symbolic", tr("Match case")),
        ("smd-whole-word-symbolic", tr("Match whole word")),
        ("smd-regex-symbolic", tr("Regular expression")),
    ]
    .map(|(icon, hint)| {
        let toggle = gtk::ToggleButton::new();
        toggle.set_icon_name(icon);
        toggle.add_css_class("find-option");
        crate::glass::tip(&toggle, hint);
        toggle.update_property(&[gtk::accessible::Property::Label(hint)]);
        line.append(&toggle);
        toggle
    });
    // Whole word and regular expression are for the few who want them
    // (Alt+W, Alt+R); each shows in the bar only while it is on.
    for toggle in [&word, &pattern] {
        toggle.set_visible(false);
        toggle.connect_toggled(|toggle| toggle.set_visible(toggle.is_active()));
    }
    let replace_toggle = gtk::ToggleButton::new();
    replace_toggle.set_icon_name("smd-find-replace-symbolic");
    replace_toggle.add_css_class("find-option");
    crate::glass::tip(&replace_toggle, tr("Find and replace"));
    replace_toggle.update_property(&[gtk::accessible::Property::Label(tr("Find and replace"))]);
    line.append(&replace_toggle);
    let close = crate::chrome::action_button("smd-close-symbolic", tr("Close search (Esc)"));
    close.add_css_class("find-option");
    line.append(&close);

    // Replace edits the Markdown, so it is offered in Source only.
    let replace_line = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let replacement = gtk::Entry::builder()
        .placeholder_text(tr("Replace with"))
        .width_chars(40)
        .hexpand(true)
        .build();
    replacement.update_property(&[gtk::accessible::Property::Label(tr("Replace with"))]);
    replace_line.append(&replacement);
    let replace_one = gtk::Button::with_label(tr("Replace"));
    let replace_all = gtk::Button::with_label(tr("Replace all"));
    for button in [&replace_one, &replace_all] {
        button.add_css_class("find-option");
        button.add_css_class("find-text");
        replace_line.append(button);
    }
    replace_line.set_visible(false);
    row.append(&replace_line);
    let source_view = editor.downgrade();

    let editor = editor.downgrade();
    let preview = preview.downgrade();
    let active = move || {
        editor
            .upgrade()
            .filter(|view| view.is_mapped())
            .or_else(|| preview.upgrade())
    };
    let view = active.clone();
    let label = status.downgrade();
    let field = input.downgrade();
    let options = [case.downgrade(), word.downgrade(), pattern.downgrade()];
    let replace_row = replace_line.downgrade();
    let replace_switch = replace_toggle.downgrade();
    let cache = Rc::new(RefCell::new(None));
    let reset = cache.clone();
    let pending = Rc::new(RefCell::new(None::<glib::SourceId>));
    let timer = pending.clone();
    let search = move |movement| {
        let (Some(view), Some(input), Some(status)) = (view(), field.upgrade(), label.upgrade())
        else {
            return;
        };
        let [case, word, pattern] = options
            .each_ref()
            .map(|button| button.upgrade().is_some_and(|button| button.is_active()));
        // Replace edits the Markdown, so it is offered where the Markdown is.
        let source = is_source(&view);
        if let Some(switch) = replace_switch.upgrade() {
            switch.set_visible(source);
            if let Some(line) = replace_row.upgrade() {
                line.set_visible(source && switch.is_active());
            }
        }
        let find = |step| select_match(&cache, &view, &input.text(), step, case, word, pattern);
        if let Some(id) = timer.borrow_mut().take() {
            id.remove();
            if !matches!(movement, Movement::Update) {
                find(Movement::Update);
            }
        }
        let (result, loose) = find(movement);
        status.set_text(&result);
        if loose {
            status.add_css_class("loose");
            status.set_tooltip_text(Some(tr(
                "No exact match. Showing close matches: spacing and punctuation ignored, small typos allowed.",
            )));
        } else {
            status.remove_css_class("loose");
            status.set_tooltip_text(None);
        }
    };
    let update = search.clone();
    let timer = pending.clone();
    let current = active.clone();
    input.connect_changed(move |field| {
        if let Some(id) = timer.borrow_mut().take() {
            id.remove();
        }
        if field.text().is_empty() || current().is_none_or(|v| v.buffer().char_count() < 32_768) {
            update(Movement::Update);
            return;
        }
        let update = update.clone();
        let slot = timer.clone();
        timer.replace(Some(glib::timeout_add_local_once(std::time::Duration::from_millis(75), move || {
            slot.take();
            update(Movement::Update);
        })));
    });
    let update = search.clone();
    input.connect_activate(move |_| update(Movement::Next));
    for button in [&case, &word, &pattern, &replace_toggle] {
        let update = search.clone();
        button.connect_toggled(move |_| update(Movement::Update));
    }
    for (id, toggle) in [("find-word", &word), ("find-regex", &pattern)] {
        let action = gio::SimpleAction::new(id, None);
        let toggle = toggle.downgrade();
        action.connect_activate(move |_, _| {
            if let Some(toggle) = toggle.upgrade() {
                toggle.set_active(!toggle.is_active());
            }
        });
        actions.add_action(&action);
    }
    for (id, button, step) in [
        ("find-previous", previous, Movement::Previous),
        ("find-next", next, Movement::Next),
    ] {
        let action = gio::SimpleAction::new(id, None);
        let run = search.clone();
        let panel = row.downgrade();
        action.connect_activate(move |_, _| {
            if let Some(panel) = panel.upgrade() {
                panel.set_visible(true);
                run(step);
            }
        });
        actions.add_action(&action);
        button.set_action_name(Some(&format!("note.{id}")));
    }

    for (button, all) in [(replace_one, false), (replace_all, true)] {
        let run = search.clone();
        let view = source_view.clone();
        let field = input.downgrade();
        let with = replacement.downgrade();
        let label = status.downgrade();
        let options = [case.downgrade(), word.downgrade(), pattern.downgrade()];
        let timer = pending.clone();
        button.connect_clicked(move |_| {
            let (Some(view), Some(field), Some(with)) = (view.upgrade(), field.upgrade(), with.upgrade()) else { return };
            if !is_source(&view) {
                return;
            }
            let [case, word, pattern] = options.each_ref().map(|button| button.upgrade().is_some_and(|button| button.is_active()));
            if timer.borrow().is_some() {
                run(Movement::Update);
            }
            let Ok(regex) = find_regex(&field.text(), case, word, pattern) else { return };
            let replaced = replace(&view.buffer(), &regex, &with.text(), pattern, all);
            run(Movement::Update);
            if all {
                if let Some(label) = label.upgrade() {
                    label.set_text(&tr("Replaced {count}").replace("{count}", &replaced.to_string()));
                }
            }
        });
    }

    let target = row.downgrade();
    let dismiss = move || {
        if let Some(id) = pending.borrow_mut().take() {
            id.remove();
        }
        reset.take();
        if let Some(row) = target.upgrade() {
            row.set_visible(false);
            if let Some(view) = active() {
                clear_view_match(&view);
                view.grab_focus();
            }
        }
    };
    let close_bar = dismiss.clone();
    close.connect_clicked(move |_| close_bar());
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let back = search.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        if key == gdk::Key::Escape {
            dismiss();
            glib::Propagation::Stop
        } else if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
            && state.contains(gdk::ModifierType::SHIFT_MASK)
        {
            back(Movement::Previous);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    row.add_controller(keys);
    let action = gio::SimpleAction::new("find", None);
    let target = row.downgrade();
    let field = input.downgrade();
    action.connect_activate(move |_, _| {
        if let (Some(row), Some(field)) = (target.upgrade(), field.upgrade()) {
            row.set_visible(true);
            field.grab_focus();
            field.select_region(0, -1);
        }
    });
    actions.add_action(&action);
    // Ctrl+H: find with the replace field ready, in Source.
    let action = gio::SimpleAction::new("replace", None);
    let target = row.downgrade();
    let field = input.downgrade();
    let with = replacement.downgrade();
    let line = replace_line.downgrade();
    let switch = replace_toggle.downgrade();
    let view = source_view.clone();
    action.connect_activate(move |_, _| {
        let (Some(row), Some(field), Some(with), Some(line)) = (target.upgrade(), field.upgrade(), with.upgrade(), line.upgrade()) else { return };
        row.set_visible(true);
        let source = view.upgrade().is_some_and(|view| is_source(&view));
        if let Some(switch) = switch.upgrade() {
            switch.set_active(source);
        }
        line.set_visible(source);
        // The replace field, once there is something to find.
        if source && !field.text().is_empty() { with.grab_focus(); with.select_region(0, -1); } else { field.grab_focus(); field.select_region(0, -1); }
    });
    actions.add_action(&action);
    open.set_action_name(Some("note.find"));
    row
}

#[derive(Clone, Copy)]
enum Movement {
    Update,
    Next,
    Previous,
}

/// Char ranges of `regex` in `text`.
fn regex_ranges(regex: &regex::Regex, text: &str) -> Vec<(usize, usize)> {
    char_ranges(text, regex.find_iter(text).map(|m| m.range()))
}

fn char_ranges(text: &str, ranges: impl IntoIterator<Item = std::ops::Range<usize>>) -> Vec<(usize, usize)> {
    let mut previous = 0;
    let mut offset = 0;
    ranges.into_iter().filter(|r| !r.is_empty()).map(|range| {
        let start = offset + text[previous..range.start].chars().count();
        previous = range.end;
        offset = start + text[range].chars().count();
        (start, offset)
    }).collect()
}

/// Close matches when there is no exact one, so a half-remembered phrase
/// still lands somewhere: first ignoring spacing and punctuation
/// ("timeseries" finds "time-series"), then allowing small typos per word
/// (one edit up to 7 letters, two beyond; the last word may be a prefix).
fn loose_ranges(term: &str) -> impl Fn(&str) -> Vec<(usize, usize)> {
    let letters: Vec<String> = term
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| regex::escape(&c.to_string()))
        .collect();
    let squeezed = (letters.len() >= 3)
        .then(|| {
            regex::RegexBuilder::new(&letters.join(r"[\s\p{P}\p{S}_]{0,3}"))
                .case_insensitive(true)
                .size_limit(1 << 20)
                .build()
                .ok()
        })
        .flatten();
    let words: Vec<Vec<char>> = term
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase().chars().collect())
        .collect();
    move |text: &str| {
        if let Some(regex) = squeezed.as_ref() {
            let found = regex_ranges(regex, text);
            if !found.is_empty() {
                return found;
            }
        }
        typo_ranges(text, &words)
    }
}

fn allowed_edits(length: usize) -> usize {
    match length {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Levenshtein distance, or `None` once it must exceed `limit`.
fn distance(a: &[char], b: &[char], limit: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        let mut best = row[0];
        for (j, y) in b.iter().enumerate() {
            let next = (row[j + 1] + 1).min(row[j] + 1).min(previous + usize::from(x != y));
            previous = row[j + 1];
            row[j + 1] = next;
            best = best.min(next);
        }
        if best > limit {
            return None;
        }
    }
    (row[b.len()] <= limit).then_some(row[b.len()])
}

fn typo_ranges(text: &str, terms: &[Vec<char>]) -> Vec<(usize, usize)> {
    if terms.is_empty() || terms.iter().all(|word| allowed_edits(word.len()) == 0) {
        return Vec::new();
    }
    // (char start, char end, lowercase chars) of each word in the text.
    let mut words = Vec::new();
    let mut current: Option<(usize, Vec<char>)> = None;
    for (index, c) in text.chars().enumerate() {
        if c.is_alphanumeric() {
            current.get_or_insert_with(|| (index, Vec::new())).1.extend(c.to_lowercase());
        } else if let Some((start, chars)) = current.take() {
            words.push((start, index, chars));
        }
    }
    if let Some((start, chars)) = current.take() {
        let end = start + chars.len();
        words.push((start, end, chars));
    }
    let last = terms.len() - 1;
    let fits = |word: &[char], term: &[char], is_last: bool| {
        let limit = allowed_edits(term.len());
        if distance(word, term, limit).is_some() {
            return true;
        }
        // The last word may still be being typed.
        is_last && term.len() >= 4 && word.len() > term.len()
            && distance(&word[..term.len()], term, limit).is_some()
    };
    let mut found = Vec::new();
    let mut index = 0;
    while index + terms.len() <= words.len() {
        if terms
            .iter()
            .enumerate()
            .all(|(k, term)| fits(&words[index + k].2, term, k == last))
        {
            found.push((words[index].0, words[index + last].1));
            index += terms.len();
        } else {
            index += 1;
        }
    }
    found
}

/// The search as a regular expression, as the find bar's options say.
pub(super) struct Matcher {
    regex: regex::Regex,
    fold: bool,
}

impl Matcher {
    /// Return original byte offsets. A partial match inside a folded scalar
    /// (one "s" inside "ß") cannot be selected or safely replaced.
    pub(super) fn ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        if !self.fold {
            return self.regex.find_iter(text).map(|m| m.range()).collect();
        }
        if text.is_ascii() {
            return self.regex.find_iter(&text.to_ascii_lowercase()).map(|m| m.range()).collect();
        }
        let mut folded = String::with_capacity(text.len());
        let mut changes = Vec::new();
        let mut cache = std::collections::HashMap::new();
        for (byte, ch) in text.char_indices() {
            if ch.is_ascii() {
                folded.push(ch.to_ascii_lowercase());
            } else {
                let part = cache.entry(ch).or_insert_with(|| glib::casefold(ch.to_string()));
                let start = folded.len();
                folded.push_str(part);
                if part.len() != ch.len_utf8() || part.chars().count() != 1 {
                    changes.push((start, folded.len(), byte + ch.len_utf8()));
                }
            }
        }
        let original = |at| {
            let i = changes.partition_point(|&(start, _, _)| start < at);
            if i == 0 { return Some(at); }
            let (_, end, byte) = changes[i - 1];
            Some(byte + at.checked_sub(end)?)
        };
        let mut ranges = Vec::new();
        let mut at = 0;
        while let Some(found) = self.regex.find_at(&folded, at) {
            if found.is_empty() { break; }
            if let (Some(a), Some(b)) = (original(found.start()), original(found.end())) {
                ranges.push(a..b);
                at = found.end();
            } else {
                at = found.start() + folded[found.start()..].chars().next().unwrap().len_utf8();
            }
        }
        ranges
    }
}

pub(super) fn find_regex(term: &str, case: bool, word: bool, pattern: bool) -> Result<Matcher, regex::Error> {
    let fold = !case && !pattern;
    let source = if pattern { term.to_owned() } else if fold { regex::escape(&glib::casefold(term)) } else { regex::escape(term) };
    let source = if word { format!(r"\b(?:{source})\b") } else { source };
    let regex = regex::RegexBuilder::new(&source).case_insensitive(!case && pattern).size_limit(1 << 20).build()?;
    Ok(Matcher { regex, fold })
}

/// Whether `view` is the editor showing Markdown (Source, not Live or Read).
fn is_source(view: &gtk::TextView) -> bool {
    view.is_mapped()
        && view.is_editable()
        && view.downcast_ref::<crate::decorations::ReaderView>().is_none_or(|reader| reader.active_projection().is_none())
}

/// Replace the active match (or, with `all`, every match) as one undoable
/// edit; `$1` groups expand when the search is a regular expression.
/// Returns how many were replaced.
fn replace(buffer: &gtk::TextBuffer, matcher: &Matcher, with: &str, pattern: bool, all: bool) -> usize {
    let (head, tail) = buffer.bounds();
    let text = buffer.text(&head, &tail, true).to_string();
    let ranges = matcher.ranges(&text);
    let expansion = |range: &std::ops::Range<usize>| {
        if !pattern { return with.to_owned(); }
        let mut out = String::new();
        if let Some(found) = matcher.regex.captures_at(&text, range.start) {
            found.expand(with, &mut out);
        }
        out
    };
    if all {
        if !ranges.is_empty() {
            let mut out = String::with_capacity(text.len());
            let mut last = 0;
            for range in &ranges {
                out.push_str(&text[last..range.start]);
                out.push_str(&expansion(range));
                last = range.end;
            }
            out.push_str(&text[last..]);
            buffer.begin_user_action();
            buffer.set_text(&out);
            buffer.end_user_action();
            buffer.place_cursor(&buffer.start_iter());
        }
        return ranges.len();
    }
    let from = buffer.mark("find-active-start").map_or_else(|| buffer.cursor_position(), |mark| buffer.iter_at_mark(&mark).offset());
    let byte = text.char_indices().nth(from.max(0) as usize).map_or(text.len(), |(at, _)| at);
    let Some(range) = ranges.iter().find(|r| r.start >= byte).or_else(|| ranges.first()) else { return 0 };
    let start = text[..range.start].chars().count() as i32;
    let end = start + text[range.clone()].chars().count() as i32;
    let out = expansion(range);
    clear_match(buffer);
    buffer.begin_user_action();
    let (mut a, mut b) = (buffer.iter_at_offset(start), buffer.iter_at_offset(end));
    buffer.delete(&mut a, &mut b);
    let mut at = buffer.iter_at_offset(start);
    buffer.insert(&mut at, &out);
    buffer.end_user_action();
    buffer.place_cursor(&buffer.iter_at_offset(start + out.chars().count() as i32));
    1
}

/// Runs a search; returns the status text and whether the matches are
/// only close ones (no exact match).
// Each match sorts by (buffer offset, order inside a table or picture);
// a table or picture is one anchor character in the reader, so its text
// is searched apart and its matches share the anchor's offset.
#[derive(Clone, Copy, PartialEq)]
enum Inside {
    Text,
    Table(usize),
    Picture,
}
struct Found {
    key: (i32, usize),
    range: (i32, i32),
    inside: Inside,
}

struct CachedMatches {
    source: glib::WeakRef<gtk::TextBuffer>,
    changed: Option<glib::SignalHandlerId>,
    stale: Rc<Cell<bool>>,
    term: String,
    options: (bool, bool, bool),
    projected: bool,
    tables: Vec<(i32, Rc<str>)>,
    pictures: Vec<(i32, Rc<str>)>,
    matches: Rc<Vec<Found>>,
    loose: bool,
}

impl Drop for CachedMatches {
    fn drop(&mut self) {
        if let (Some(source), Some(handler)) = (self.source.upgrade(), self.changed.take()) {
            source.disconnect(handler);
        }
    }
}

fn select_match(
    cache: &RefCell<Option<CachedMatches>>,
    view: &gtk::TextView,
    term: &str,
    movement: Movement,
    case: bool,
    word: bool,
    pattern: bool,
) -> (String, bool) {
    let buffer = view.buffer();
    let projection = active_projection(view);
    let search_buffer = projection
        .as_ref()
        .map_or(&buffer, |projection| projection.source_buffer());
    if term.trim().is_empty() {
        cache.take();
        clear_view_match(view);
        return (String::new(), false);
    }
    let reader = view
        .downcast_ref::<crate::decorations::ReaderView>()
        .filter(|_| projection.is_none());
    let tables = reader.map(|reader| reader.searchable_tables()).unwrap_or_default();
    let pictures = reader.map(|reader| reader.searchable_pictures()).unwrap_or_default();

    // Source changes invalidate even equal-length substitutions. Reader
    // pictures and tables can finish loading independently of buffer edits.
    let options = (case, word, pattern);
    let previous = cache.borrow().as_ref().filter(|old| {
        !old.stale.get() && old.term == term && old.options == options
            && old.projected == projection.is_some()
            && old.source.upgrade().as_ref() == Some(search_buffer)
            && old.tables == tables && old.pictures == pictures
    }).map(|old| (old.matches.clone(), old.loose));
    let reuse = previous.is_some();
    let (matches, loose) = if let Some(found) = previous {
        found
    } else {
        cache.take();
        let Ok(regex) = find_regex(term, case, word, pattern) else {
            clear_view_match(view);
            return (tr("Invalid pattern").into(), false);
        };
        let (head, tail) = search_buffer.bounds();
        let text = search_buffer.slice(&head, &tail, true);
        let collect = |ranges: &dyn Fn(&str) -> Vec<(usize, usize)>| {
            let mut matches: Vec<Found> = ranges(&text)
                .into_iter()
                .map(|(from, to)| Found { key: (from as i32, 0), range: (from as i32, to as i32), inside: Inside::Text })
                .collect();
            for (anchor, table_text) in &tables {
                for (order, (from, _)) in ranges(table_text).into_iter().enumerate() {
                    matches.push(Found { key: (*anchor, order + 1), range: (*anchor, anchor + 1), inside: Inside::Table(from) });
                }
            }
            for (anchor, picture_text) in &pictures {
                for (order, _) in ranges(picture_text).into_iter().enumerate() {
                    matches.push(Found { key: (*anchor, order + 1), range: (*anchor, anchor + 1), inside: Inside::Picture });
                }
            }
            matches.sort_by_key(|found| found.key);
            matches
        };
        let mut matches = collect(&|text| char_ranges(text, regex.ranges(text)));
        let mut loose = false;
        if matches.is_empty() && !pattern {
            matches = collect(&loose_ranges(term));
            loose = !matches.is_empty();
        }
        let stale = Rc::new(Cell::new(false));
        let dirty = stale.clone();
        let changed = search_buffer.connect_changed(move |_| dirty.set(true));
        let matches = Rc::new(matches);
        cache.replace(Some(CachedMatches {
            source: search_buffer.downgrade(), changed: Some(changed), stale,
            term: term.to_owned(), options, projected: projection.is_some(),
            tables, pictures, matches: matches.clone(), loose,
        }));
        (matches, loose)
    };
    if matches.is_empty() {
        clear_view_match(view);
        return (tr("No matches").into(), false);
    }
    let cursor = search_buffer.cursor_position();
    let offset_of = |name| {
        buffer
            .mark(name)
            .map_or(cursor, |mark| buffer.iter_at_mark(&mark).offset())
    };
    let (start, end) = if let Some(projection) = projection.as_ref() {
        projection
            .find_range()
            .map_or((cursor, cursor), |range| (range.start, range.end))
    } else {
        (offset_of("find-active-start"), offset_of("find-active-end"))
    };
    // Scrolling does not move the insertion mark. Start a new query in
    // the viewport if the old selection or caret has scrolled away.
    let visible = view.visible_rect();
    let (start, end) = if matches!(movement, Movement::Update) && visible.height() > 0 {
        let source = |y| {
            let offset = view.line_at_y(y).0.offset();
            projection.as_ref().map_or(offset, |p| p.to_source(offset))
        };
        let top = source(visible.y());
        let at = projection.as_ref().map_or(start, |p| p.to_view(start));
        let rect = view.iter_location(&buffer.iter_at_offset(at));
        if start < top || rect.y() >= visible.y() + visible.height() {
            (top, top)
        } else {
            (start, end)
        }
    } else { (start, end) };
    // The active match inside a table or picture, remembered beside the marks.
    let inner = unsafe { view.data::<(i32, usize)>("find-table-key").map(|key| *key.as_ref()) }
        .filter(|(anchor, _)| *anchor == start)
        .map_or(0, |(_, order)| order);
    let (current_start, current_end) = if inner > 0 { ((start, inner), (start, inner)) } else { ((start, 0), (end, 0)) };
    let index = match movement {
        Movement::Update => matches.partition_point(|found| found.key < current_start) % matches.len(),
        Movement::Next => {
            if inner > 0 {
                matches.partition_point(|found| found.key <= current_end) % matches.len()
            } else {
                matches.partition_point(|found| found.key.0 < current_end.0) % matches.len()
            }
        }
        Movement::Previous => {
            (matches.partition_point(|found| found.key < current_start) + matches.len() - 1) % matches.len()
        }
    };
    let chosen = &matches[index];
    let (from, to) = chosen.range;
    if reuse {
        clear_active(&buffer);
    } else {
        clear_match(&buffer);
    }
    if let Some(reader) = reader {
        reader.highlight_table_match(match chosen.inside {
            Inside::Table(at) => Some((from, at)),
            _ => None,
        });
        reader.highlight_picture_match((chosen.inside == Inside::Picture).then_some(from));
    }
    unsafe {
        if chosen.inside != Inside::Text {
            view.set_data("find-table-key", chosen.key);
        } else {
            let _ = view.steal_data::<(i32, usize)>("find-table-key");
        }
    }
    let range = projection.as_ref().map_or_else(|| from..to, |projection| projection.reveal_find(from..to));
    let mut start = buffer.iter_at_offset(range.start);
    let end = buffer.iter_at_offset(range.end);
    // Close matches are marked in a cooler colour than exact ones.
    let name = if loose { "find-active-loose" } else { "find-active" };
    let tag = buffer.tag_table().lookup(name).unwrap_or_else(|| {
        let (background, foreground) = if loose { ("#a9c9ef", "#10233a") } else { ("#f2c492", "#38220f") };
        let tag = gtk::TextTag::builder()
            .name(name)
            .background(background)
            .foreground(foreground)
            .build();
        if loose {
            tag.set_underline(gtk::pango::Underline::Error);
        }
        buffer.tag_table().add(&tag);
        tag
    });
    // Every other match in the text gets a quieter wash, as in Typora and
    // Obsidian (not in Live, whose projection maps offsets itself).
    if !reuse && projection.is_none() {
        let other = buffer.tag_table().lookup("find-other").unwrap_or_else(|| {
            let tag = gtk::TextTag::builder()
                .name("find-other")
                .background_rgba(&gtk::gdk::RGBA::new(0.95, 0.77, 0.57, 0.38))
                .build();
            buffer.tag_table().add(&tag);
            tag.set_priority(0);
            tag
        });
        for found in matches.iter().filter(|found| found.inside == Inside::Text).take(5_000) {
            buffer.apply_tag(&other, &buffer.iter_at_offset(found.range.0), &buffer.iter_at_offset(found.range.1));
        }
    }
    if chosen.inside == Inside::Text {
        buffer.apply_tag(&tag, &start, &end);
    }
    buffer.create_mark(Some("find-active-start"), &start, false);
    buffer.create_mark(Some("find-active-end"), &end, true);
    if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
        reader.jump(&start, 0.14);
    } else {
        view.scroll_to_iter(&mut start, 0.12, false, 0.0, 0.0);
    }
    let position = format!("{} / {}", index + 1, matches.len());
    if loose {
        (trf!("No exact match · close {position}", position = position), true)
    } else {
        (position, false)
    }
}

fn active_projection(
    view: &gtk::TextView,
) -> Option<std::rc::Rc<crate::live_projection::Projection>> {
    view.downcast_ref::<crate::decorations::ReaderView>()?
        .active_projection()
}

fn clear_view_match(view: &gtk::TextView) {
    clear_match(&view.buffer());
    if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
        reader.highlight_table_match(None);
        reader.highlight_picture_match(None);
    }
    if let Some(projection) = active_projection(view) {
        projection.clear_find();
    }
}

fn clear_match(buffer: &gtk::TextBuffer) {
    if buffer.tag_table().lookup("find-other").is_some() {
        let (head, tail) = buffer.bounds();
        buffer.remove_tag_by_name("find-other", &head, &tail);
    }
    clear_active(buffer);
}

fn clear_active(buffer: &gtk::TextBuffer) {
    if let (Some(start), Some(end)) = (
        buffer.mark("find-active-start"),
        buffer.mark("find-active-end"),
    ) {
        for name in ["find-active", "find-active-loose"] {
            if let Some(tag) = buffer.tag_table().lookup(name) {
                buffer.remove_tag(&tag, &buffer.iter_at_mark(&start), &buffer.iter_at_mark(&end));
            }
        }
        buffer.delete_mark(&start);
        buffer.delete_mark(&end);
    }
}

#[cfg(test)]
mod loose_tests {
    use super::*;

    fn found<'a>(term: &str, text: &'a str) -> Vec<String> {
        loose_ranges(term)(text)
            .into_iter()
            .map(|(a, b)| text.chars().skip(a).take(b - a).collect())
            .collect()
    }

    #[gtk::test]
    fn steps_reuse_results_until_the_source_or_options_change() {
        let view = gtk::TextView::new();
        let buffer = view.buffer();
        buffer.set_text("Cat cat cat");
        buffer.place_cursor(&buffer.start_iter());
        let cache = RefCell::default();
        let step = |movement, case| select_match(&cache, &view, "cat", movement, case, false, false).0;
        assert_eq!(step(Movement::Update, false), "1 / 3");
        let first = cache.borrow().as_ref().unwrap().matches.clone();
        assert_eq!(step(Movement::Next, false), "2 / 3");
        assert!(Rc::ptr_eq(&first, &cache.borrow().as_ref().unwrap().matches));
        assert_eq!(step(Movement::Previous, false), "1 / 3");
        assert_eq!(step(Movement::Update, true), "1 / 2");
        buffer.set_text("Cat dog cat");
        assert_eq!(step(Movement::Next, true), "1 / 1");
    }

    #[test]
    fn folded_matches_respect_scalar_boundaries() {
        let hits = |query| find_regex(query, false, false, false).unwrap().ranges("ßs ﬃ İ");
        assert_eq!(hits("s"), [2..3]);
        assert!(hits("fi").is_empty());
        assert!(hits("i").is_empty());
        assert_eq!(hits("i\u{307}"), [8..10]);
    }

    #[gtk::test]
    fn folded_literals_keep_source_ranges_when_replacing() {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text("🧪 Straße STRASSE ﬃ");
        let word = find_regex("strasse", false, true, false).unwrap();
        assert_eq!(replace(&buffer, &word, "road", false, true), 2);
        let ligature = find_regex("ffi", false, false, false).unwrap();
        assert_eq!(replace(&buffer, &ligature, "x", false, false), 1);
        assert_eq!(buffer.text(&buffer.start_iter(), &buffer.end_iter(), true), "🧪 road road x");
    }

    #[gtk::test]
    fn search_starts_in_scrolled_view() {
        let view = gtk::TextView::new();
        let buffer = view.buffer();
        buffer.set_text(&"needle\n".repeat(100));
        buffer.place_cursor(&buffer.start_iter());
        let scroll = gtk::ScrolledWindow::builder().child(&view).build();
        let window = gtk::Window::builder().child(&scroll).default_height(200).default_width(300).build();
        window.present();
        let spin = || {
            let main = glib::MainLoop::new(None, false);
            let stop = main.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(100), move || stop.quit());
            main.run();
        };
        spin();
        scroll.vadjustment().set_value(500.0);
        spin();
        let top = view.line_at_y(view.visible_rect().y()).0.offset();
        let result = select_match(&RefCell::default(), &view, "needle", Movement::Update, false, false, false);
        window.close();
        assert!(top > 0);
        assert_eq!(result.0, format!("{} / 100", top / 7 + 1));
    }

    #[gtk::test]
    fn replaces_one_then_all_as_undoable_edits() {
        let buffer = gtk::TextBuffer::new(None);
        buffer.set_text("cat concat Cat cat");
        let word = find_regex("cat", false, true, false).unwrap();
        buffer.place_cursor(&buffer.iter_at_offset(1));
        assert_eq!(replace(&buffer, &word, "dog", false, false), 1);
        let text = |buffer: &gtk::TextBuffer| buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        assert_eq!(text(&buffer), "cat concat dog cat");
        assert_eq!(replace(&buffer, &word, "$0!", false, true), 2);
        assert_eq!(text(&buffer), "$0! concat dog $0!");
        buffer.set_text("me@home");
        let groups = find_regex(r"(\w+)@(\w+)", true, false, true).unwrap();
        assert_eq!(replace(&buffer, &groups, "$2 at $1", true, true), 1);
        assert_eq!(text(&buffer), "home at me");
    }

    #[test]
    fn ignores_spacing_and_punctuation() {
        assert_eq!(found("timeseries", "A time-series model"), ["time-series"]);
        assert_eq!(found("non max suppression", "Non-max suppression (NMS)"), ["Non-max suppression"]);
    }

    #[test]
    fn tolerates_small_typos() {
        assert_eq!(found("silhoutte", "the silhouette score"), ["silhouette"]);
        assert_eq!(found("gradiant decent", "use gradient descent here"), ["gradient descent"]);
        assert_eq!(found("bootsrap", "bootstrap samples"), ["bootstrap"]);
        assert!(found("cat", "a car").is_empty(), "short words need an exact match");
    }
}
