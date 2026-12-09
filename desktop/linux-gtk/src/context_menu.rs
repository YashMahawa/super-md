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
    /// A picture under the pointer, with its copy choices.
    media: Option<crate::media_copy::Media>,
    /// A table under the pointer (its frame holds the copy actions).
    table: Option<gtk::Overlay>,
    /// The code block under the pointer: its source.
    code: Option<String>,
    /// The formula under the pointer: its TeX, and whether it is a display one.
    math: Option<(String, bool)>,
    /// That formula's drawing, for Copy as image.
    formula: Option<gdk::Paintable>,
}

/// Finds the code block or formula at a point of a view, from the note's
/// source (the Live and Source editors).
pub(super) type BlockProbe = Rc<dyn Fn(&gtk::TextView, &gtk::TextIter) -> Option<smd_document::Copyable>>;

pub(super) fn attach(view: &gtk::TextView, probe: Option<crate::media_copy::Probe>, block: Option<BlockProbe>) {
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
    for name in ["copy-svg", "copy-png", "copy-image"] {
        add(name, Box::new(move |view, target| {
            if let Some(media) = &target.media {
                crate::media_copy::run(view.upcast_ref(), media, name);
            }
        }));
    }
    for name in ["copy-markdown", "copy-image"] {
        add(&format!("table-{name}"), Box::new(move |_, target| {
            if let Some(frame) = &target.table {
                let _ = frame.activate_action(&format!("table.{name}"), None);
            }
        }));
    }
    add("copy-code", Box::new(|view, target| {
        if let Some(code) = &target.code {
            crate::media_copy::copy_text(view.upcast_ref(), code);
        }
    }));
    add("copy-latex", Box::new(|view, target| {
        if let Some((tex, _)) = &target.math {
            crate::media_copy::copy_text(view.upcast_ref(), tex);
        }
    }));
    add("copy-formula-image", Box::new(|view, target| {
        if let Some(formula) = &target.formula {
            crate::media_copy::copy_paintable(view.upcast_ref(), formula);
        }
    }));
    view.insert_action_group("ctx", Some(&actions));
    view.add_css_class("has-context-menu");

    // The menu for widget point (`x`, `y`): from a right-click, or from an
    // outer view passing on a click in this one (`ctx.menu-at`).
    let open: Rc<dyn Fn(&gtk::TextView, f64, f64)> = Rc::new(move |view: &gtk::TextView, x: f64, y: f64| {
        let view = view.clone();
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
            target.media = probe.as_ref().and_then(|probe| probe(&view, x, y));
            target.table = crate::table::copy_table_at(&view, x, y);
            let reader = view.downcast_ref::<crate::decorations::ReaderView>();
            // A block (code, a display formula) counts anywhere in its box,
            // not only on its glyphs: the nearest text position.
            let near = clicked.clone().or_else(|| {
                let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
                view.iter_at_location(bx, by).or_else(|| Some(view.line_at_y(by).0))
            });
            let found = near.as_ref().and_then(|iter| {
                block.as_ref().and_then(|probe| probe(&view, iter)).or_else(|| {
                    let reader = reader?;
                    reader
                        .code_source_at(iter)
                        .map(smd_document::Copyable::Code)
                        .or_else(|| reader.math_source_near(iter).map(|(tex, display)| smd_document::Copyable::Math { tex, display }))
                })
            });
            (target.code, target.math) = match found {
                Some(smd_document::Copyable::Code(code)) => (Some(code), None),
                Some(smd_document::Copyable::Math { tex, display }) => (None, Some((tex, display))),
                None => (None, None),
            };
            target.formula = target.math.as_ref().and_then(|_| {
                reader
                    .and_then(|reader| reader.formula_paintable_at(x, y))
                    .or_else(|| clicked.as_ref().and_then(gtk::TextIter::paintable).filter(|_| target.media.is_none()))
            });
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
    let menu_at = gio::SimpleAction::new("menu-at", Some(glib::VariantTy::new("(dd)").unwrap()));
    let (weak, show) = (view.downgrade(), open.clone());
    menu_at.connect_activate(move |_, point| {
        if let (Some(view), Some((x, y))) = (weak.upgrade(), point.and_then(|point| point.get::<(f64, f64)>())) {
            show(&view, x, y);
        }
    });
    actions.add_action(&menu_at);
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = view.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(view) = weak.upgrade() else { return };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        // A view nested in this one (a step card) shows its own menu: GTK
        // delivers the press here, short of it.
        if let Some((inner, point)) = nested_menu(&view, x, y) {
            let _ = inner.activate_action("ctx.menu-at", Some(&(f64::from(point.x()), f64::from(point.y())).to_variant()));
            return;
        }
        open(&view, x, y);
    });
    view.add_controller(click);
}

/// The view nested in `view` with its own menu (a step card's) under
/// widget point (`x`, `y`), and the point in it. Found by bounds: GTK's
/// pick stops at the text window, short of anchored widgets.
fn nested_menu(view: &gtk::TextView, x: f64, y: f64) -> Option<(gtk::Widget, gtk::graphene::Point)> {
    nested_view(view, x, y, "has-context-menu")
}

/// The outermost view inside `view` carrying css `class` under (`x`, `y`),
/// with the point in its coordinates.
pub(super) fn nested_view(view: &gtk::TextView, x: f64, y: f64, class: &str) -> Option<(gtk::Widget, gtk::graphene::Point)> {
    fn search(widget: &gtk::Widget, view: &gtk::TextView, point: &gtk::graphene::Point, class: &str) -> Option<(gtk::Widget, gtk::graphene::Point)> {
        let mut child = widget.first_child();
        while let Some(current) = child {
            if current.is_drawable() && current.compute_bounds(view).is_some_and(|bounds| bounds.contains_point(point)) {
                if current.has_css_class(class) {
                    let local = view.compute_point(&current, point)?;
                    return Some((current, local));
                }
                if let Some(found) = search(&current, view, point, class) {
                    return Some(found);
                }
            }
            child = current.next_sibling();
        }
        None
    }
    search(view.upcast_ref(), view, &gtk::graphene::Point::new(x as f32, y as f32), class)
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
    if let Some(media) = &target.media {
        let section = gio::Menu::new();
        for (label, name) in crate::media_copy::choices(media) {
            section.append(Some(label), Some(&format!("ctx.{name}")));
        }
        menu.append_section(None, &section);
    }
    if target.table.is_some() {
        let section = gio::Menu::new();
        section.append(Some(tr("Copy as Markdown")), Some("ctx.table-copy-markdown"));
        section.append(Some(tr("Copy as image")), Some("ctx.table-copy-image"));
        menu.append_section(None, &section);
    }
    if target.code.is_some() {
        let section = gio::Menu::new();
        section.append(Some(tr("Copy code")), Some("ctx.copy-code"));
        menu.append_section(None, &section);
    }
    if target.math.is_some() {
        let section = gio::Menu::new();
        section.append(Some(tr("Copy LaTeX")), Some("ctx.copy-latex"));
        if target.formula.is_some() {
            section.append(Some(tr("Copy as image")), Some("ctx.copy-formula-image"));
        }
        menu.append_section(None, &section);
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
    crate::glass::fit_menu_height(&popover);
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
