use gtk::{gdk, gio, glib, prelude::*};

pub(super) fn bar(
    actions: &gio::SimpleActionGroup,
    open: &gtk::Button,
    editor: &gtk::TextView,
    preview: &gtk::TextView,
) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("find-bar");
    row.set_visible(false);

    let field = gtk::Entry::builder()
        .placeholder_text("Find in note")
        .primary_icon_name("smd-find-symbolic")
        .hexpand(true)
        .build();
    field.update_property(&[gtk::accessible::Property::Label("Find in note")]);
    let status = gtk::Label::new(None);
    status.add_css_class("find-status");
    let previous = crate::chrome::action_button("smd-caret-down-symbolic", "Previous match");
    previous.add_css_class("reverse-icon");
    let next = crate::chrome::action_button("smd-caret-down-symbolic", "Next match");
    let close = crate::chrome::action_button("smd-close-symbolic", "Close find");
    for button in [&previous, &next, &close] {
        button.add_css_class("icon-button");
    }
    row.append(&field);
    row.append(&status);
    row.append(&previous);
    row.append(&next);
    row.append(&close);

    let editor = editor.clone();
    let preview = preview.clone();
    let active_view = move || {
        if editor.is_mapped() {
            editor.clone()
        } else {
            preview.clone()
        }
    };
    let view = active_view.clone();
    let result_label = status.downgrade();
    let search = move |field: &gtk::Entry, movement: Movement| {
        let text = field.text();
        let result = if text.is_empty() || select_match(&view(), &text, movement) {
            ""
        } else {
            "No matches"
        };
        if let Some(label) = result_label.upgrade() {
            label.set_text(result);
        }
    };
    let update = search.clone();
    field.connect_changed(move |field| update(field, Movement::Update));
    let advance = search.clone();
    field.connect_activate(move |field| advance(field, Movement::Next));
    for (button, movement) in [(previous, Movement::Previous), (next, Movement::Next)] {
        let field = field.downgrade();
        let search = search.clone();
        button.connect_clicked(move |_| {
            if let Some(field) = field.upgrade() {
                search(&field, movement);
            }
        });
    }

    let target = row.downgrade();
    let dismiss = move || {
        if let Some(row) = target.upgrade() {
            row.set_visible(false);
            active_view().grab_focus();
        }
    };
    let close_bar = dismiss.clone();
    close.connect_clicked(move |_| close_bar());
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            dismiss();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    row.add_controller(keys);

    let action = gio::SimpleAction::new("find", None);
    let target = row.downgrade();
    let entry = field.downgrade();
    action.connect_activate(move |_, _| {
        if let (Some(row), Some(field)) = (target.upgrade(), entry.upgrade()) {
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

fn select_match(view: &gtk::TextView, term: &str, movement: Movement) -> bool {
    let buffer = view.buffer();
    let cursor = buffer.iter_at_offset(buffer.cursor_position());
    let flags = gtk::TextSearchFlags::CASE_INSENSITIVE
        | gtk::TextSearchFlags::TEXT_ONLY
        | gtk::TextSearchFlags::VISIBLE_ONLY;
    let start = buffer.selection_bounds().map_or(cursor, |(start, end)| {
        if matches!(movement, Movement::Next) {
            end
        } else {
            start
        }
    });
    let found = if matches!(movement, Movement::Previous) {
        start
            .backward_search(term, flags, None)
            .or_else(|| buffer.end_iter().backward_search(term, flags, None))
    } else {
        start
            .forward_search(term, flags, None)
            .or_else(|| buffer.start_iter().forward_search(term, flags, None))
    };
    if let Some((mut start, end)) = found {
        buffer.select_range(&start, &end);
        view.scroll_to_iter(&mut start, 0.12, false, 0.0, 0.0);
        true
    } else {
        false
    }
}
