use gtk::prelude::*;
use crate::i18n::tr;
use gtk::{gdk, gio, glib, pango};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub(super) struct Location {
    pub root: gio::File,
    pub folder: gio::File,
}

impl Location {
    pub fn new(folder: gio::File) -> Self {
        Self {
            root: folder.clone(),
            folder,
        }
    }
}

/// Where a note opened from Recent or the switcher shows in the folder
/// list: its own folder, inside the current workspace when it belongs to it.
pub(super) fn location_for(current: &Option<Location>, file: &gio::File) -> Option<Location> {
    let parent = file.parent()?;
    let root = current
        .as_ref()
        .filter(|active| active.root.path().zip(file.path()).is_some_and(|(root, path)| path.starts_with(root)))
        .map_or_else(|| parent.clone(), |active| active.root.clone());
    Some(Location { root, folder: parent })
}

pub(super) fn sidebar(
    choose: &gtk::Button,
    actions: &gio::SimpleActionGroup,
    current: Rc<RefCell<Option<Location>>>,
    open_note: impl Fn(gio::File, Location) + 'static,
    search_notes: impl Fn(Option<Location>) + 'static,
) -> gtk::Box {
    let open_note: Rc<dyn Fn(gio::File, Location)> = Rc::new(open_note);
    let heading = gtk::Label::builder()
        .label(tr("Folder"))
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::Middle)
        .hexpand(true)
        .build();
    heading.add_css_class("title-4");
    let up = crate::chrome::action_button("smd-caret-down-symbolic", tr("Parent folder"));
    up.add_css_class("reverse-icon");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    header.append(&up);
    header.append(&heading);

    let filter_entry = gtk::Entry::builder()
        .placeholder_text(tr("Filter this folder"))
        .primary_icon_name("smd-folder-search-symbolic")
        .build();
    filter_entry.update_property(&[gtk::accessible::Property::Label(tr("Filter this folder"))]);
    let query = Rc::new(RefCell::new(String::new()));
    // The folder's note-bearing subfolders, from a shared background walk.
    let scan: Rc<RefCell<Option<Rc<crate::note_folders::NoteFolders>>>> = Rc::default();
    let term = query.clone();
    let hidden = scan.clone();
    let filter = gtk::CustomFilter::new(move |item| {
        let Some(info) = item.downcast_ref::<gio::FileInfo>() else {
            return false;
        };
        if is_folder(info) {
            let empty = hidden.borrow().as_ref().is_some_and(|scan| {
                file_of(info).and_then(|file| file.path()).is_some_and(|path| scan.is_empty(&path))
            });
            if empty {
                return false;
            }
        } else if !is_note(info) {
            return false;
        }
        let term = term.borrow();
        term.trim().is_empty() || crate::quick_switcher::match_name(&info.display_name(), &term).is_some()
    });
    let filter_change = filter.clone();
    let filter_change_scan = filter.clone();
    let typed = query.clone();
    let ranking = query.clone();
    let order = gtk::CustomSorter::new(move |a, b| {
        let Some(a) = a.downcast_ref::<gio::FileInfo>() else {
            return gtk::Ordering::Equal;
        };
        let Some(b) = b.downcast_ref::<gio::FileInfo>() else {
            return gtk::Ordering::Equal;
        };
        // While filtering, the best match leads, as in the quick switcher;
        // otherwise folders first, then names.
        let term = ranking.borrow();
        let score = |info: &gio::FileInfo| {
            crate::quick_switcher::match_name(&info.display_name(), &term).map_or(0, |(score, _)| score)
        };
        let best = if term.trim().is_empty() { std::cmp::Ordering::Equal } else { score(b).cmp(&score(a)) };
        match best.then_with(|| is_folder(b).cmp(&is_folder(a))).then_with(|| {
            a.display_name()
                .to_lowercase()
                .cmp(&b.display_name().to_lowercase())
        }) {
            std::cmp::Ordering::Less => gtk::Ordering::Smaller,
            std::cmp::Ordering::Equal => gtk::Ordering::Equal,
            std::cmp::Ordering::Greater => gtk::Ordering::Larger,
        }
    });
    // One monitored listing per shown folder level; a change in any of
    // them (after its first load) refreshes the note-bearing walk.
    let level = {
        let (filter, order, scan) = (filter.clone(), order.clone(), scan.clone());
        Rc::new(move |folder: Option<&gio::File>| {
            let directory = gtk::DirectoryList::new(
                Some("standard::name,standard::display-name,standard::type"),
                folder,
            );
            directory.set_monitored(true);
            let scan = Rc::downgrade(&scan);
            directory.connect_items_changed(move |directory, _, _, _| {
                if !directory.is_loading() {
                    if let Some(scan) = scan.upgrade().and_then(|scan| scan.borrow().clone()) {
                        scan.changed();
                    }
                }
            });
            let filtered = gtk::FilterListModel::new(Some(directory), Some(filter.clone()));
            gtk::SortListModel::new(Some(filtered), Some(order.clone()))
        })
    };
    let top = level(None);
    let directory = top.model().and_downcast::<gtk::FilterListModel>().and_then(|model| model.model()).and_downcast::<gtk::DirectoryList>().unwrap();
    let filtered = top.model().and_downcast::<gtk::FilterListModel>().unwrap();
    let children = level.clone();
    let tree = gtk::TreeListModel::new(top.clone(), false, false, move |item| {
        let info = item.downcast_ref::<gio::FileInfo>()?;
        if !is_folder(info) {
            return None;
        }
        let file = file_of(info)?;
        Some(children(Some(&file)).upcast())
    });
    let rows = gtk::SingleSelection::new(Some(tree.clone()));
    rows.set_autoselect(false);
    rows.set_can_unselect(true);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        row.add_css_class("workspace-item");
        row.append(&gtk::Image::new());
        row.append(
            &gtk::Label::builder()
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build(),
        );
        // The chevron folds the folder; a click anywhere on a folder row
        // does the same.
        let expander = gtk::TreeExpander::new();
        expander.set_indent_for_icon(true);
        expander.set_indent_for_depth(true);
        expander.set_child(Some(&row));
        item.set_child(Some(&expander));
        activate_on_click(item, &expander);
    });
    let marking = query.clone();
    factory.connect_bind(move |_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(tree_row) = item.item().and_downcast::<gtk::TreeListRow>() else {
            return;
        };
        let Some(info) = tree_row.item().and_downcast::<gio::FileInfo>() else {
            return;
        };
        let expander = item.child().and_downcast::<gtk::TreeExpander>().unwrap();
        expander.set_list_row(Some(&tree_row));
        follow_expansion(&expander, &tree_row);
        let row = expander.child().unwrap();
        let icon = row.first_child().and_downcast::<gtk::Image>().unwrap();
        let label = row.last_child().and_downcast::<gtk::Label>().unwrap();
        icon.set_icon_name(Some(if is_folder(&info) {
            "smd-folder-symbolic"
        } else {
            "smd-file-symbolic"
        }));
        let name = info.display_name();
        let term = marking.borrow();
        match crate::quick_switcher::match_name(&name, &term).filter(|_| !term.trim().is_empty()) {
            Some((_, letters)) => label.set_markup(&crate::quick_switcher::marked(&name, &letters)),
            None => label.set_text(&name),
        }
        crate::glass::tip_when_truncated(&row, &label, &name);
    });
    factory.connect_unbind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        if let Some(expander) = item.child().and_downcast::<gtk::TreeExpander>() {
            forget_expansion(&expander);
            expander.set_list_row(None);
        }
    });
    let list = gtk::ListView::new(Some(rows.clone()), Some(factory.clone()));
    {
        // Typing re-filters, re-ranks and re-marks the matched letters.
        let (list, factory) = (list.downgrade(), factory.clone());
        filter_entry.connect_changed(move |field| {
            typed.replace(field.text().to_lowercase());
            filter_change.changed(gtk::FilterChange::Different);
            order.changed(gtk::SorterChange::Different);
            if let Some(list) = list.upgrade() {
                list.set_factory(None::<&gtk::ListItemFactory>);
                list.set_factory(Some(&factory));
            }
        });
        let keys = gtk::EventControllerKey::new();
        let field = filter_entry.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(field) = field.upgrade().filter(|field| !field.text().is_empty()) {
                    field.set_text("");
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        filter_entry.add_controller(keys);
    }
    list.add_css_class("workspace-list");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    let list_status = status.clone();
    directory.connect_error_notify(move |model| {
        if let Some(error) = model.error() {
            list_status.set_text(&error.message());
            list_status.set_visible(true);
        } else {
            list_status.set_visible(false);
        }
    });
    let empty = gtk::Label::builder()
        .label(tr("No names here match. Search across notes looks inside every note."))
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .css_classes(["workspace-empty"])
        .build();
    {
        let (empty, field) = (empty.downgrade(), filter_entry.downgrade());
        filtered.connect_items_changed(move |model, _, _, _| {
            if let (Some(empty), Some(field)) = (empty.upgrade(), field.upgrade()) {
                empty.set_visible(model.n_items() == 0 && !field.text().trim().is_empty());
            }
        });
    }
    let browser = gtk::Box::new(gtk::Orientation::Vertical, 10);
    browser.add_css_class("workspace-browser");
    browser.set_width_request(244);
    browser.set_vexpand(true);
    browser.append(&header);
    browser.append(&filter_entry);
    let search = crate::chrome::labeled_action("smd-folder-search-symbolic", tr("Search across notes"));
    search.add_css_class("pill");
    search.set_action_name(Some("note.search-workspace"));
    crate::glass::tip(&search, tr("Search across notes (Ctrl+Shift+F)"));
    browser.append(&search);
    browser.append(&status);
    browser.append(&empty);
    browser.append(&scroll);
    track_active_note(&browser, &rows, current.clone());
    {
        // Collapse all, beside the folder name.
        let collapse = crate::chrome::action_button("smd-contents-symbolic", tr("Collapse all folders"));
        collapse.add_css_class("collapse-all");
        let (tree, location) = (tree.downgrade(), current.clone());
        collapse.connect_clicked(move |_| {
            let Some(tree) = tree.upgrade() else { return };
            if let Some(root) = location.borrow().as_ref().and_then(|active| active.folder.path()) {
                crate::note_folders::collapse_under(&root);
            }
            for index in (0..tree.n_items()).rev() {
                if let Some(row) = tree.item(index).and_downcast::<gtk::TreeListRow>() {
                    if row.depth() == 0 && row.is_expanded() {
                        row.set_expanded(false);
                    }
                }
            }
        });
        header.append(&collapse);
    }

    let up_button = up.downgrade();
    let apply = Rc::new(move |location: Option<Location>| {
        if let Some(up) = up_button.upgrade() {
            up.set_sensitive(
                location
                    .as_ref()
                    .is_some_and(|loc| !loc.folder.equal(&loc.root)),
            );
        }
        let folder = location.as_ref().map(|loc| &loc.folder);
        let label = folder
            .and_then(gio::File::basename)
            .map(|part| part.to_string_lossy().into_owned());
        heading.set_text(label.as_deref().unwrap_or(tr("Folder")));
        let root = folder.and_then(gio::File::path);
        let same = scan.borrow().as_ref().map(|scan| scan.root().to_path_buf()) == root;
        if !same {
            let shared = root.as_deref().map(crate::note_folders::NoteFolders::for_root);
            if let Some(shared) = &shared {
                shared.follow(&filter_change_scan);
            }
            scan.replace(shared);
            filter_change_scan.changed(gtk::FilterChange::Different);
        }
        if directory.file().as_ref() != folder {
            directory.set_file(folder);
        }
    });
    let set_location = {
        let apply = apply.clone();
        let current = current.clone();
        Rc::new(move |location: Location| {
            current.replace(Some(location.clone()));
            apply(Some(location));
        })
    };
    let browse = set_location.clone();
    entry_menu(&list, current.clone(), open_note.clone(), Rc::new(move |location| browse(location)));
    let initial = current.clone();
    browser.connect_map(move |_| apply(initial.borrow().clone()));
    let location = current.clone();
    let update = set_location.clone();
    up.connect_clicked(move |_| {
        let active = location.borrow().clone();
        if let Some(active) = active {
            if !active.folder.equal(&active.root) {
                if let Some(folder) = active.folder.parent() {
                    update(Location {
                        root: active.root,
                        folder,
                    });
                }
            }
        }
    });
    let location = current.clone();
    list.connect_activate(move |_, position| {
        let Some(active) = location.borrow().clone() else {
            return;
        };
        let Some(row) = rows.item(position).and_downcast::<gtk::TreeListRow>() else {
            return;
        };
        let Some(info) = row.item().and_downcast::<gio::FileInfo>() else {
            return;
        };
        if is_folder(&info) {
            row.set_expanded(!row.is_expanded());
        } else if let Some(file) = file_of(&info).filter(|_| is_note(&info)) {
            open_note.as_ref()(file, active);
        }
    });
    let search = gio::SimpleAction::new("search-workspace", None);
    let location = current.clone();
    search.connect_activate(move |_, _| search_notes(location.borrow().clone()));
    actions.add_action(&search);
    choose.connect_clicked(move |button| {
        let Some(parent) = button.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let dialog = gtk::FileDialog::builder()
            .title(tr("Open workspace folder"))
            .build();
        if let Some(active) = current.borrow().as_ref() {
            dialog.set_initial_folder(Some(&active.folder));
        }
        let set_location = set_location.clone();
        dialog.select_folder(Some(&parent), gio::Cancellable::NONE, move |result| {
            if let Ok(folder) = result {
                set_location(Location::new(folder));
            }
        });
    });
    browser
}

/// Select the note open in this window's active tab, so the folder list
/// shows where you are, as Qt highlights the current note.
fn track_active_note(browser: &gtk::Box, rows: &gtk::SingleSelection, current: Rc<RefCell<Option<Location>>>) {
    // Event driven: re-checked when the active note changes, the folder's
    // listing changes or the sidebar is shown; never on a timer.
    let (weak_browser, weak_rows) = (browser.downgrade(), rows.downgrade());
    let sync = Rc::new(move || -> bool {
        let (Some(browser), Some(rows)) = (weak_browser.upgrade(), weak_rows.upgrade()) else {
            return false;
        };
        if !browser.is_mapped() {
            return true;
        }
        let window = browser.root().and_downcast::<gtk::Window>();
        let active = crate::tabs::agent_tabs().into_iter().find(|tab| {
            tab.active
                && tab.host.upgrade().is_some_and(|host| Some(host.window.upcast_ref::<gtk::Window>()) == window.as_ref())
        });
        let file = active.filter(|tab| !tab.document.untitled.get()).map(|tab| tab.document.file.clone());
        let _ = &current;
        // Any shown row, at any depth of the tree.
        let position = file
            .as_ref()
            .and_then(|file| (0..rows.n_items()).find(|&index| row_file(rows.item(index).as_ref()).is_some_and(|(row, _)| row.equal(file))))
            .unwrap_or(gtk::INVALID_LIST_POSITION);
        if rows.selected() != position {
            rows.set_selected(position);
        }
        true
    });
    let watch = sync.clone();
    crate::tabs::on_active_note_changed(move || watch());
    let watch = sync.clone();
    rows.connect_items_changed(move |_, _, _, _| {
        let watch = watch.clone();
        glib::idle_add_local_once(move || { watch(); });
    });
    browser.connect_map(move |_| { sync(); });
}

/// Rows open on a single click without GTK's single-click mode, which also
/// selects whatever row the pointer hovers and made the current note's
/// highlight jump. Keyboard activation (Enter) still goes through the view.
pub(super) fn activate_on_click(item: &gtk::ListItem, row: &impl IsA<gtk::Widget>) {
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.connect_pressed(|gesture, _, _, _| { gesture.set_state(gtk::EventSequenceState::Claimed); });
    let target = item.downgrade();
    click.connect_released(move |gesture, presses, _, _| {
        let (Some(item), Some(widget)) = (target.upgrade(), gesture.widget()) else { return };
        if presses == 1 && item.position() != gtk::INVALID_LIST_POSITION {
            let _ = widget.activate_action("list.activate-item", Some(&item.position().to_variant()));
        }
    });
    row.add_controller(click);
}

/// Right-click on a folder entry, as Qt's `folderEntryMenu`: open, new
/// note or folder here, rename, show in Files and copy the path.
fn entry_menu(
    list: &gtk::ListView,
    current: Rc<RefCell<Option<Location>>>,
    open_note: Rc<dyn Fn(gio::File, Location)>,
    open_folder: Rc<dyn Fn(Location)>,
) {
    let target: Rc<RefCell<Option<(gio::File, bool)>>> = Rc::default();
    let actions = gio::SimpleActionGroup::new();
    let anchor: Rc<RefCell<(f64, f64)>> = Rc::default();
    let add = |name: &str, run: Rc<dyn Fn(&gtk::ListView, gio::File, bool)>| {
        let action = gio::SimpleAction::new(name, None);
        let (list, target) = (list.downgrade(), target.clone());
        action.connect_activate(move |_, _| {
            let picked = target.borrow().clone();
            if let (Some(list), Some((file, folder))) = (list.upgrade(), picked) {
                run(&list, file, folder);
            }
        });
        actions.add_action(&action);
    };
    let (location, opener, browse) = (current.clone(), open_note.clone(), open_folder.clone());
    add("open", Rc::new(move |_, file, folder| {
        // A note opens; a folder becomes the list's top.
        let Some(active) = location.borrow().clone() else { return };
        if folder {
            browse(Location { root: active.root, folder: file });
        } else {
            opener.as_ref()(file, active);
        }
    }));
    add("reveal", Rc::new(|list, file, _| {
        let window = list.root().and_downcast::<gtk::Window>();
        gtk::FileLauncher::new(Some(&file)).open_containing_folder(window.as_ref(), gio::Cancellable::NONE, |_| {});
    }));
    add("copy-path", Rc::new(|list, file, _| {
        list.clipboard().set_text(&file.parse_name());
        notify(list, tr("Path copied."));
    }));
    let point = anchor.clone();
    add("rename", Rc::new(move |list, file, _| {
        let is_open = crate::tabs::agent_tabs().iter().any(|tab| tab.document.file.equal(&file));
        if is_open {
            notify(list, tr("Close this note before renaming it."));
            return;
        }
        let name = file.basename().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let target = file.clone();
        ask_name(list, *point.borrow(), tr("Rename"), &name, tr("Rename"), move |list, next| {
            if let Err(error) = target.set_display_name(&next, gio::Cancellable::NONE) {
                notify(list, &trf!("Could not rename: {error}", error = error.message()));
            }
        });
    }));
    let (point, location, opener) = (anchor.clone(), current.clone(), open_note.clone());
    add("new-note", Rc::new(move |list, file, folder| {
        let Some(active) = location.borrow().clone() else { return };
        let parent = if folder { file } else { file.parent().unwrap_or(active.folder.clone()) };
        let opener = opener.clone();
        ask_name(list, *point.borrow(), tr("New note"), &format!("{}.md", tr("Untitled")), tr("Create"), move |list, name| {
            let name = if is_note_path(std::path::Path::new(&name)) { name } else { format!("{name}.md") };
            let note = parent.child(&name);
            match note.create(gio::FileCreateFlags::NONE, gio::Cancellable::NONE) {
                Ok(_) => opener.as_ref()(note, Location { root: active.root.clone(), folder: parent.clone() }),
                Err(error) => notify(list, &trf!("Could not create the note: {error}", error = error.message())),
            }
        });
    }));
    let (point, location) = (anchor.clone(), current.clone());
    add("new-folder", Rc::new(move |list, file, folder| {
        let Some(active) = location.borrow().clone() else { return };
        let parent = if folder { file } else { file.parent().unwrap_or(active.folder) };
        ask_name(list, *point.borrow(), tr("New folder"), tr("New folder"), tr("Create"), move |list, name| {
            if let Err(error) = parent.child(&name).make_directory(gio::Cancellable::NONE) {
                notify(list, &trf!("Could not create the folder: {error}", error = error.message()));
            }
        });
    }));
    list.insert_action_group("entry", Some(&actions));

    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(list) = gesture.widget().and_downcast::<gtk::ListView>() else {
            return;
        };
        let Some(active) = current.borrow().clone() else { return };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        // The row under the pointer; empty space means the folder itself.
        let picked = list
            .pick(x, y, gtk::PickFlags::DEFAULT)
            .and_then(|widget| {
                std::iter::successors(Some(widget), |widget| widget.parent())
                    .find_map(|widget| widget.downcast::<gtk::TreeExpander>().ok())
            })
            .and_then(|expander| row_file(expander.list_row().map(|row| row.upcast::<glib::Object>()).as_ref()));
        let on_entry = picked.is_some();
        let (file, folder) = picked.unwrap_or((active.folder.clone(), true));
        target.replace(Some((file, folder)));
        anchor.replace((x, y));
        let menu = gio::Menu::new();
        if on_entry {
            let first = gio::Menu::new();
            first.append(Some(if folder { tr("Open folder") } else { tr("Open note") }), Some("entry.open"));
            menu.append_section(None, &first);
        }
        let create = gio::Menu::new();
        create.append(Some(if folder && on_entry { tr("New note in this folder…") } else { tr("New note…") }), Some("entry.new-note"));
        create.append(Some(if folder && on_entry { tr("New folder inside…") } else { tr("New folder…") }), Some("entry.new-folder"));
        menu.append_section(None, &create);
        let manage = gio::Menu::new();
        if on_entry {
            manage.append(Some(tr("Rename…")), Some("entry.rename"));
        }
        manage.append(Some(tr("Show in Files")), Some("entry.reveal"));
        manage.append(Some(tr("Copy path")), Some("entry.copy-path"));
        menu.append_section(None, &manage);
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.add_css_class("note-context-menu");
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_parent(&list);
        crate::glass::frost(&popover, 19.0, "surface-low");
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
    });
    list.add_controller(click);
}

/// A small name prompt anchored where the menu opened.
fn ask_name(
    list: &gtk::ListView,
    (x, y): (f64, f64),
    title: &str,
    initial: &str,
    confirm: &str,
    done: impl Fn(&gtk::ListView, String) + 'static,
) {
    let popover = gtk::Popover::new();
    popover.add_css_class("name-prompt");
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["name-prompt-title"]).build());
    let entry = gtk::Entry::builder().text(initial).width_chars(24).activates_default(true).build();
    column.append(&entry);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    entry.update_property(&[gtk::accessible::Property::Label(title)]);
    let cancel = gtk::Button::with_label(tr("Cancel"));
    cancel.add_css_class("flat");
    let ok = gtk::Button::with_label(confirm);
    ok.add_css_class("export-primary");
    buttons.append(&cancel);
    buttons.append(&ok);
    column.append(&buttons);
    popover.set_child(Some(&column));
    crate::glass::frost(&popover, 24.0, "surface-high");
    popover.set_parent(list);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    let done = Rc::new(done);
    let submit = {
        let (popover, entry, list) = (popover.downgrade(), entry.downgrade(), list.downgrade());
        Rc::new(move || {
            let (Some(popover), Some(entry), Some(list)) = (popover.upgrade(), entry.upgrade(), list.upgrade()) else {
                return;
            };
            let name = entry.text().trim().to_owned();
            if name.is_empty() || name.contains('/') || name == "." || name == ".." {
                entry.add_css_class("error");
                return;
            }
            popover.popdown();
            done(&list, name);
        })
    };
    let run = submit.clone();
    entry.connect_activate(move |_| run());
    ok.connect_clicked(move |_| submit());
    let closer = popover.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(popover) = closer.upgrade() {
            popover.popdown();
        }
    });
    popover.popup();
    // Select the name without its extension, as file managers do.
    let stem = initial.rsplit_once('.').map_or(initial.chars().count(), |(stem, _)| stem.chars().count());
    entry.grab_focus();
    entry.select_region(0, stem as i32);
}

fn notify(widget: &impl IsA<gtk::Widget>, message: &str) {
    let _ = widget.activate_action("note.notify", Some(&message.to_variant()));
}

/// The file a listed entry stands for (`GtkDirectoryList` attaches it).
fn file_of(info: &gio::FileInfo) -> Option<gio::File> {
    info.attribute_object("standard::file").and_downcast::<gio::File>()
}

/// The file of a folder-list row, and whether it is a folder.
fn row_file(item: Option<&glib::Object>) -> Option<(gio::File, bool)> {
    let info = item?.downcast_ref::<gtk::TreeListRow>()?.item().and_downcast::<gio::FileInfo>()?;
    Some((file_of(&info)?, is_folder(&info)))
}

/// Expand a bound folder row the folder list showed expanded last time,
/// and remember each expand or collapse while it is bound. (Rows are made
/// on demand and dropped when unused, so this lives with the bound item.)
fn follow_expansion(expander: &gtk::TreeExpander, row: &gtk::TreeListRow) {
    forget_expansion(expander);
    let Some((file, true)) = row_file(Some(row.upcast_ref())) else { return };
    let Some(path) = file.path() else { return };
    if crate::note_folders::is_expanded(&path) && !row.is_expanded() {
        // Not while the list is binding.
        let row = row.clone();
        glib::idle_add_local_once(move || row.set_expanded(true));
    }
    let handler = row.connect_expanded_notify(move |row| crate::note_folders::set_expanded(&path, row.is_expanded()));
    // SAFETY: this key only ever holds this tuple.
    unsafe { expander.set_data("smd-expansion", (row.downgrade(), handler)) };
}

fn forget_expansion(expander: &gtk::TreeExpander) {
    // SAFETY: as in `follow_expansion`.
    let old = unsafe { expander.steal_data::<(glib::WeakRef<gtk::TreeListRow>, glib::SignalHandlerId)>("smd-expansion") };
    if let Some((row, handler)) = old {
        if let Some(row) = row.upgrade() {
            row.disconnect(handler);
        }
    }
}

fn is_folder(info: &gio::FileInfo) -> bool {
    info.file_type() == gio::FileType::Directory
}

fn is_note(info: &gio::FileInfo) -> bool {
    info.file_type() == gio::FileType::Regular && is_note_path(&info.name())
}

pub(super) fn is_note_path(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|suffix| {
        ["md", "markdown", "reze", "smd", "fmd", "txt"]
            .iter()
            .any(|extension| suffix.eq_ignore_ascii_case(extension))
    })
}
