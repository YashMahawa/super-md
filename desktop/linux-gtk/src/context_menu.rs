//! Right-click menus for the note views, as the Qt reader's and editor's:
//! edit actions that apply, link actions on a link, and selection actions
//! (Search Google, ask an assistant) when text is selected. GTK's stock
//! menu showed Undo and Redo greyed out (the note keeps its own history)
//! and nothing for links or selections.

use gtk::prelude::*;
use crate::i18n::tr;
use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

/// Words for one menu: the selection and the link under the pointer.
#[derive(Default)]
struct Target {
    selection: String,
    link: Option<String>,
}

pub(super) fn attach(view: &gtk::TextView) {
    let target = Rc::new(RefCell::new(Target::default()));
    let actions = gio::SimpleActionGroup::new();
    let add = |name: &str, run: Box<dyn Fn(&gtk::TextView, &Target)>| {
        let action = gio::SimpleAction::new(name, None);
        let (view, target) = (view.downgrade(), target.clone());
        action.connect_activate(move |_, _| {
            if let Some(view) = view.upgrade() {
                run(&view, &target.borrow());
            }
        });
        actions.add_action(&action);
    };
    add("open-link", Box::new(|view, target| {
        if let Some(href) = &target.link {
            crate::links::activate(view, href);
        }
    }));
    add("copy-link", Box::new(|view, target| {
        if let Some(href) = &target.link {
            view.clipboard().set_text(href);
        }
    }));
    add("google", Box::new(|view, target| {
        let query: String = glib::Uri::escape_string(target.selection.trim(), None, false).into();
        let url = format!("https://www.google.com/search?q={query}");
        if url.len() > 8000 {
            notify(view, tr("This selection is too long for a search. Select a smaller excerpt."));
            return;
        }
        launch(view, &url);
    }));
    add("assistant", Box::new(|view, target| {
        // As Qt: no assistant has a prefill-only link, so the excerpt goes
        // to the clipboard and the person reviews it before sending.
        view.clipboard().set_text(&target.selection);
        launch(view, "https://chatgpt.com/");
        notify(view, tr("Selected text copied. Paste it into ChatGPT, review it, then send."));
    }));
    view.insert_action_group("ctx", Some(&actions));

    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = view.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(view) = weak.upgrade() else { return };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let buffer = view.buffer();
        // A click outside the selection moves the caret there, as GTK and
        // Qt do, so Paste lands where the person pointed.
        let clicked = crate::links::iter_at(&view, x, y);
        if let Some(iter) = &clicked {
            let inside = buffer
                .selection_bounds()
                .is_some_and(|(start, end)| iter.in_range(&start, &end) || iter == &end);
            if !inside && view.is_editable() {
                buffer.place_cursor(iter);
            }
        }
        {
            let mut target = target.borrow_mut();
            target.selection = buffer
                .selection_bounds()
                .map(|(start, end)| buffer.text(&start, &end, false).to_string())
                .unwrap_or_default();
            target.link = clicked.as_ref().and_then(crate::links::href_at);
        }
        // The spelling checker fills the view's extra menu from its own
        // right-click handler; read it once that has run.
        let weak = view.downgrade();
        let target = target.clone();
        glib::idle_add_local_once(move || {
            if let Some(view) = weak.upgrade() {
                popup(&view, &target.borrow(), x, y);
            }
        });
    });
    view.add_controller(click);
}

fn popup(view: &gtk::TextView, target: &Target, x: f64, y: f64) {
    let editable = view.is_editable();
    let selected = !target.selection.trim().is_empty();
    let menu = gio::Menu::new();
    if editable {
        // Suggestions and "Add to dictionary" stay separate groups.
        if let Some(spelling) = view.extra_menu().filter(|menu| menu.n_items() > 0) {
            let sections: Vec<_> =
                (0..spelling.n_items()).filter_map(|index| spelling.item_link(index, "section")).collect();
            if sections.is_empty() {
                menu.append_section(None, &spelling);
            }
            for section in &sections {
                menu.append_section(None, section);
            }
        }
    }
    if let Some(href) = &target.link {
        let section = gio::Menu::new();
        let external = href.contains("://") || href.starts_with("mailto:");
        section.append(Some(if external { tr("Open link") } else { tr("Open linked note") }), Some("ctx.open-link"));
        section.append(Some(tr("Copy link address")), Some("ctx.copy-link"));
        menu.append_section(None, &section);
    }
    let edit = gio::Menu::new();
    if editable {
        edit.append(Some(tr("Undo")), Some("note.undo"));
        edit.append(Some(tr("Redo")), Some("note.redo"));
        menu.append_section(None, &edit);
    }
    let clipboard = gio::Menu::new();
    if editable {
        clipboard.append(Some(tr("Cut")), Some("clipboard.cut"));
    }
    clipboard.append(Some(tr("Copy")), Some("clipboard.copy"));
    if editable {
        clipboard.append(Some(tr("Paste")), Some("clipboard.paste"));
        clipboard.append(Some(tr("Paste as plain text")), Some("note.paste-plain"));
    }
    clipboard.append(Some(tr("Select all")), Some("selection.select-all"));
    menu.append_section(None, &clipboard);
    if selected {
        let section = gio::Menu::new();
        section.append(Some(tr("Search Google")), Some("ctx.google"));
        section.append(Some(tr("Ask ChatGPT…")), Some("ctx.assistant"));
        menu.append_section(None, &section);
    }
    let note = gio::Menu::new();
    if editable {
        note.append(Some(tr("Insert image or file…")), Some("note.insert-media"));
    }
    note.append(Some(tr("Find in note")), Some("note.find"));
    if !editable {
        note.append(Some(tr("Edit in Live")), Some("note.mode-live"));
    }
    menu.append_section(None, &note);

    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.add_css_class("note-context-menu");
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_parent(view);
    crate::glass::frost(&popover, 19.0, "surface-low");
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        // Unparent after the activated item has run.
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

fn launch(view: &gtk::TextView, url: &str) {
    let window = view.root().and_downcast::<gtk::Window>();
    gtk::UriLauncher::new(url).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
}

fn notify(view: &gtk::TextView, message: &str) {
    let _ = view.activate_action("note.notify", Some(&message.to_variant()));
}
