use gtk::{gdk, gio, glib, prelude::*};
use crate::i18n::tr;

pub(super) fn bar(
    actions: &gio::SimpleActionGroup,
    open: &gtk::Button,
    editor: &gtk::TextView,
    preview: &gtk::TextView,
) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    row.add_css_class("find-bar");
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
    row.append(&input);
    let status = gtk::Label::new(None);
    crate::glass::install(&status);
    status.add_css_class("find-status");
    row.append(&status);
    let previous = crate::chrome::action_button("smd-find-previous-symbolic", tr("Previous match (Shift+Enter)"));
    let next = crate::chrome::action_button("smd-find-next-symbolic", tr("Next match (Enter)"));
    for button in [&previous, &next] {
        button.add_css_class("find-option");
        row.append(button);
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
        row.append(&toggle);
        toggle
    });
    let close = crate::chrome::action_button("smd-close-symbolic", tr("Close search (Esc)"));
    close.add_css_class("find-option");
    row.append(&close);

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
    let search = move |movement| {
        let (Some(view), Some(input), Some(status)) = (view(), field.upgrade(), label.upgrade())
        else {
            return;
        };
        let [case, word, pattern] = options
            .each_ref()
            .map(|button| button.upgrade().is_some_and(|button| button.is_active()));
        let (result, loose) = select_match(&view, &input.text(), movement, case, word, pattern);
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
    input.connect_changed(move |_| update(Movement::Update));
    let update = search.clone();
    input.connect_activate(move |_| update(Movement::Next));
    for button in [case, word, pattern] {
        let update = search.clone();
        button.connect_toggled(move |_| update(Movement::Update));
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

    let target = row.downgrade();
    let dismiss = move || {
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
    let mut previous = 0;
    let mut offset = 0usize;
    regex
        .find_iter(text)
        .filter(|found| !found.is_empty())
        .map(|found| {
            let start = offset + text[previous..found.start()].chars().count();
            let end = start + text[found.range()].chars().count();
            previous = found.end();
            offset = end;
            (start, end)
        })
        .collect()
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

/// Runs a search; returns the status text and whether the matches are
/// only close ones (no exact match).
fn select_match(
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
        clear_view_match(view);
        return (String::new(), false);
    }
    let source = if pattern { term.to_owned() } else { regex::escape(term) };
    let source = if word { format!(r"\b(?:{source})\b") } else { source };
    let Ok(regex) = regex::RegexBuilder::new(&source)
        .case_insensitive(!case)
        .size_limit(1 << 20)
        .build()
    else {
        clear_view_match(view);
        return (tr("Invalid pattern").into(), false);
    };
    let (head, tail) = search_buffer.bounds();
    let text = search_buffer.slice(&head, &tail, true);
    let reader = view
        .downcast_ref::<crate::decorations::ReaderView>()
        .filter(|_| projection.is_none());
    let tables = reader.map(|reader| reader.searchable_tables()).unwrap_or_default();
    let pictures = reader.map(|reader| reader.searchable_pictures()).unwrap_or_default();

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
    let mut matches = collect(&|text| regex_ranges(&regex, text));
    let mut loose = false;
    if matches.is_empty() && !pattern {
        matches = collect(&loose_ranges(term));
        loose = !matches.is_empty();
    }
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
    clear_match(&buffer);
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
    let range = projection.map_or_else(|| from..to, |projection| projection.reveal_find(from..to));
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
    if let (Some(start), Some(end)) = (
        buffer.mark("find-active-start"),
        buffer.mark("find-active-end"),
    ) {
        for name in ["find-active", "find-active-loose"] {
            buffer.remove_tag_by_name(name, &buffer.iter_at_mark(&start), &buffer.iter_at_mark(&end));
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
