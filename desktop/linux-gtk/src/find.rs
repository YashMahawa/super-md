use gtk::{gdk, gio, glib, prelude::*};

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
        .placeholder_text("Find in this note")
        .width_chars(40)
        .hexpand(true)
        .build();
    input.update_property(&[gtk::accessible::Property::Label("Find in note")]);
    row.append(&input);
    let status = gtk::Label::new(None);
    status.add_css_class("find-status");
    row.append(&status);
    let previous = crate::chrome::action_button("smd-find-previous-symbolic", "Previous match (Shift+Enter)");
    let next = crate::chrome::action_button("smd-find-next-symbolic", "Next match (Enter)");
    for button in [&previous, &next] {
        button.add_css_class("find-option");
        row.append(button);
    }
    let [case, word, pattern] = [
        ("smd-match-case-symbolic", "Match case"),
        ("smd-whole-word-symbolic", "Match whole word"),
        ("smd-regex-symbolic", "Regular expression"),
    ]
    .map(|(icon, hint)| {
        let toggle = gtk::ToggleButton::new();
        toggle.set_icon_name(icon);
        toggle.add_css_class("find-option");
        toggle.set_tooltip_text(Some(hint));
        toggle.update_property(&[gtk::accessible::Property::Label(hint)]);
        row.append(&toggle);
        toggle
    });
    let close = crate::chrome::action_button("smd-close-symbolic", "Close search (Esc)");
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
        let result = select_match(&view, &input.text(), movement, case, word, pattern);
        status.set_text(&result);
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

fn select_match(
    view: &gtk::TextView,
    term: &str,
    movement: Movement,
    case: bool,
    word: bool,
    pattern: bool,
) -> String {
    let buffer = view.buffer();
    let projection = active_projection(view);
    let search_buffer = projection
        .as_ref()
        .map_or(&buffer, |projection| projection.source_buffer());
    if term.is_empty() {
        clear_view_match(view);
        return String::new();
    }
    let term = if pattern {
        term.to_owned()
    } else {
        regex::escape(term)
    };
    let source = if word {
        format!(r"\b(?:{term})\b")
    } else {
        term
    };
    let Ok(regex) = regex::RegexBuilder::new(&source)
        .case_insensitive(!case)
        .size_limit(1 << 20)
        .build()
    else {
        clear_view_match(view);
        return "Invalid pattern".into();
    };
    let (head, tail) = search_buffer.bounds();
    let text = search_buffer.slice(&head, &tail, true);
    let character_ranges = |text: &str| {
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
            .collect::<Vec<_>>()
    };
    // Each match sorts by (buffer offset, order inside a table); a table is
    // one anchor character in the reader, so its cells' text is searched
    // apart and its matches share the anchor's offset.
    struct Found {
        key: (i32, usize),
        range: (i32, i32),
        table: Option<usize>,
    }
    let mut matches: Vec<Found> = character_ranges(&text)
        .into_iter()
        .map(|(from, to)| Found { key: (from as i32, 0), range: (from as i32, to as i32), table: None })
        .collect();
    let reader = view
        .downcast_ref::<crate::decorations::ReaderView>()
        .filter(|_| projection.is_none());
    if let Some(reader) = reader {
        for (anchor, table_text) in reader.searchable_tables() {
            for (order, (from, _)) in character_ranges(&table_text).into_iter().enumerate() {
                matches.push(Found { key: (anchor, order + 1), range: (anchor, anchor + 1), table: Some(from) });
            }
        }
        matches.sort_by_key(|found| found.key);
    }
    if matches.is_empty() {
        clear_view_match(view);
        return "No matches".into();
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
    // The active match inside a table, remembered beside the marks.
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
        reader.highlight_table_match(chosen.table.map(|at| (from, at)));
    }
    unsafe {
        if chosen.table.is_some() {
            view.set_data("find-table-key", chosen.key);
        } else {
            let _ = view.steal_data::<(i32, usize)>("find-table-key");
        }
    }
    let range = projection.map_or_else(|| from..to, |projection| projection.reveal_find(from..to));
    let mut start = buffer.iter_at_offset(range.start);
    let end = buffer.iter_at_offset(range.end);
    let tag = buffer.tag_table().lookup("find-active").unwrap_or_else(|| {
        let tag = gtk::TextTag::builder()
            .name("find-active")
            .background("#f2c492")
            .foreground("#38220f")
            .build();
        buffer.tag_table().add(&tag);
        tag
    });
    if chosen.table.is_none() {
        buffer.apply_tag(&tag, &start, &end);
    }
    buffer.create_mark(Some("find-active-start"), &start, false);
    buffer.create_mark(Some("find-active-end"), &end, true);
    if let Some(reader) = view.downcast_ref::<crate::decorations::ReaderView>() {
        reader.jump(&start, 0.14);
    } else {
        view.scroll_to_iter(&mut start, 0.12, false, 0.0, 0.0);
    }
    format!("{} / {}", index + 1, matches.len())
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
        buffer.remove_tag_by_name(
            "find-active",
            &buffer.iter_at_mark(&start),
            &buffer.iter_at_mark(&end),
        );
        buffer.delete_mark(&start);
        buffer.delete_mark(&end);
    }
}
