use gtk::prelude::*;
use gtk::{gio, pango};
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

pub(super) fn sidebar(
    window: &gtk::ApplicationWindow,
    choose: &gtk::Button,
    actions: &gio::SimpleActionGroup,
    initial: Option<Location>,
    open_note: impl Fn(gio::File, Location) + 'static,
    search_notes: impl Fn(Option<Location>) + 'static,
) -> gtk::Box {
    let current = Rc::new(RefCell::new(initial));
    let heading = gtk::Label::builder()
        .label("Folder")
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::Middle)
        .hexpand(true)
        .build();
    heading.add_css_class("title-4");
    let up = crate::chrome::action_button("smd-caret-down-symbolic", "Parent folder");
    up.add_css_class("reverse-icon");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    header.append(&up);
    header.append(&heading);

    let filter_entry = gtk::Entry::builder()
        .placeholder_text("Filter this folder")
        .primary_icon_name("smd-folder-search-symbolic")
        .build();
    filter_entry.update_property(&[gtk::accessible::Property::Label("Filter this folder")]);
    let directory = gtk::DirectoryList::new(
        Some("standard::name,standard::display-name,standard::type"),
        gio::File::NONE,
    );
    directory.set_monitored(true);
    let query = Rc::new(RefCell::new(String::new()));
    let term = query.clone();
    let filter = gtk::CustomFilter::new(move |item| {
        let Some(info) = item.downcast_ref::<gio::FileInfo>() else {
            return false;
        };
        if !is_folder(info) && !is_note(info) {
            return false;
        }
        info.display_name()
            .to_lowercase()
            .contains(term.borrow().as_str())
    });
    let filter_change = filter.clone();
    filter_entry.connect_changed(move |field| {
        query.replace(field.text().to_lowercase());
        filter_change.changed(gtk::FilterChange::Different);
    });
    let filtered = gtk::FilterListModel::new(Some(directory.clone()), Some(filter));
    let order = gtk::CustomSorter::new(|a, b| {
        let Some(a) = a.downcast_ref::<gio::FileInfo>() else {
            return gtk::Ordering::Equal;
        };
        let Some(b) = b.downcast_ref::<gio::FileInfo>() else {
            return gtk::Ordering::Equal;
        };
        match is_folder(b).cmp(&is_folder(a)).then_with(|| {
            a.display_name()
                .to_lowercase()
                .cmp(&b.display_name().to_lowercase())
        }) {
            std::cmp::Ordering::Less => gtk::Ordering::Smaller,
            std::cmp::Ordering::Equal => gtk::Ordering::Equal,
            std::cmp::Ordering::Greater => gtk::Ordering::Larger,
        }
    });
    let children = gtk::SortListModel::new(Some(filtered), Some(order));
    let rows = gtk::SingleSelection::new(Some(children));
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
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(info) = item.item().and_downcast::<gio::FileInfo>() else {
            return;
        };
        let row = item.child().unwrap();
        let icon = row.first_child().and_downcast::<gtk::Image>().unwrap();
        let label = row.last_child().and_downcast::<gtk::Label>().unwrap();
        icon.set_icon_name(Some(if is_folder(&info) {
            "smd-folder-symbolic"
        } else {
            "smd-file-symbolic"
        }));
        label.set_text(&info.display_name());
        row.set_tooltip_text(Some(&info.display_name()));
    });
    let list = gtk::ListView::new(Some(rows.clone()), Some(factory));
    list.set_single_click_activate(true);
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
    let browser = gtk::Box::new(gtk::Orientation::Vertical, 10);
    browser.add_css_class("workspace-browser");
    browser.set_width_request(244);
    browser.set_vexpand(true);
    browser.append(&header);
    browser.append(&filter_entry);
    let search = crate::chrome::labeled_action("smd-folder-search-symbolic", "Search across notes");
    search.add_css_class("pill");
    search.set_action_name(Some("note.search-workspace"));
    search.set_tooltip_text(Some("Search across notes (Ctrl+Shift+F)"));
    browser.append(&search);
    browser.append(&status);
    browser.append(&scroll);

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
        heading.set_text(label.as_deref().unwrap_or("Folder"));
        directory.set_file(folder);
    });
    let set_location = {
        let apply = apply.clone();
        let current = current.clone();
        Rc::new(move |location: Location| {
            current.replace(Some(location.clone()));
            apply(Some(location));
        })
    };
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
    let update = set_location.clone();
    list.connect_activate(move |_, position| {
        let Some(active) = location.borrow().clone() else {
            return;
        };
        let Some(info) = rows.item(position).and_downcast::<gio::FileInfo>() else {
            return;
        };
        let file = active.folder.child(info.name());
        if is_folder(&info) {
            update(Location {
                root: active.root,
                folder: file,
            });
        } else if is_note(&info) {
            open_note(file, active);
        }
    });
    let search = gio::SimpleAction::new("search-workspace", None);
    let location = current.clone();
    search.connect_activate(move |_, _| search_notes(location.borrow().clone()));
    actions.add_action(&search);
    let parent = window.downgrade();
    choose.connect_clicked(move |_| {
        let Some(parent) = parent.upgrade() else {
            return;
        };
        let dialog = gtk::FileDialog::builder()
            .title("Open workspace folder")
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

fn is_folder(info: &gio::FileInfo) -> bool {
    info.file_type() == gio::FileType::Directory
}

fn is_note(info: &gio::FileInfo) -> bool {
    info.file_type() == gio::FileType::Regular && is_note_path(&info.name())
}

pub(super) fn is_note_path(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|suffix| {
        ["md", "markdown", "smd", "fmd", "txt"]
            .iter()
            .any(|extension| suffix.eq_ignore_ascii_case(extension))
    })
}
