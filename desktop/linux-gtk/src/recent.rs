use crate::chrome;
use crate::i18n::tr;
use gtk::{gio, glib, pango, prelude::*};
use std::cell::OnceCell;
use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;

const LIMIT: usize = 12;
type Entry = (String, bool);

thread_local! {
    static RECENT: OnceCell<gio::ListStore> = const { OnceCell::new() };
}

fn path() -> PathBuf {
    // Tests never read or write the person's own list.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("supermd-test-recent-{}.json", std::process::id()));
    }
    glib::user_config_dir().join("super-md/native-gtk-recent.json")
}

/// A scratch file that is not a note someone opened: an editor's or a
/// tool's temporary copy (`*.tmp`, `.goutputstream-*`, `name.md.~1~`), or
/// anything in a temporary or cache folder.
fn is_scratch(uri: &str) -> bool {
    let Some(path) = gio::File::for_uri(uri).path() else { return false };
    let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let scratch_name = name.ends_with(".tmp")
        || name.contains(".tmp.")
        || name.contains(".tmp-")
        || name.starts_with(".goutputstream")
        || name.ends_with('~')
        || name.ends_with(".swp")
        || name.ends_with(".part");
    let folders = [std::env::temp_dir(), PathBuf::from("/tmp"), PathBuf::from("/var/tmp"), glib::user_cache_dir()];
    scratch_name || folders.iter().any(|folder| !folder.as_os_str().is_empty() && path.starts_with(folder))
}

fn model() -> gio::ListStore {
    RECENT.with(|slot| {
        slot.get_or_init(|| {
            let model = gio::ListStore::new::<glib::BoxedAnyObject>();
            let entries = std::fs::File::open(path())
                .ok()
                .and_then(|file| {
                    serde_json::from_reader::<_, Vec<Entry>>(file.take(64 * 1024)).ok()
                })
                .unwrap_or_default();
            // Scratch files remembered by older builds are dropped for good.
            let kept: Vec<Entry> = entries.iter().filter(|(uri, _)| !is_scratch(uri)).cloned().collect();
            if kept.len() != entries.len() {
                if let Err(error) = persist(&kept) {
                    eprintln!("Could not save recent notes: {error}");
                }
            }
            for entry in kept.into_iter().take(LIMIT) {
                model.append(&glib::BoxedAnyObject::new(entry));
            }
            model
        })
        .clone()
    })
}

fn entries() -> Vec<Entry> {
    let model = model();
    (0..model.n_items())
        .filter_map(|i| model.item(i).and_downcast::<glib::BoxedAnyObject>())
        .map(|note| note.borrow::<Entry>().clone())
        .collect()
}

/// Save `notes` and show them.
fn store(notes: Vec<Entry>) {
    if let Err(error) = persist(&notes) {
        eprintln!("Could not save recent notes: {error}");
    }
    let model = model();
    let rows: Vec<_> = notes.into_iter().map(glib::BoxedAnyObject::new).collect();
    model.splice(0, model.n_items(), &rows);
}

fn replace(uri: &str, pin: bool) {
    if let Some(notes) = touched(entries(), uri, pin) {
        store(notes);
    }
}

/// `notes` after opening `uri` (moved to the front of the unpinned notes)
/// or toggling its pin; `None` when nothing changes.
fn touched(mut notes: Vec<Entry>, uri: &str, pin: bool) -> Option<Vec<Entry>> {
    let position = notes.iter().position(|(file, _)| file == uri);
    let pinned = notes.iter().take_while(|(_, pinned)| *pinned).count();
    if !pin && (position.is_some_and(|i| i <= pinned) || pinned == LIMIT) {
        return None;
    }
    let mut note = position.map_or_else(|| (uri.to_owned(), false), |i| notes.remove(i));
    if pin {
        note.1 = !note.1;
    }
    let first_unpinned = notes.partition_point(|(_, pinned)| *pinned);
    notes.insert(first_unpinned, note);
    notes.truncate(LIMIT);
    Some(notes)
}

/// `notes` without `uri`.
fn without(mut notes: Vec<Entry>, uri: &str) -> Vec<Entry> {
    notes.retain(|(file, _)| file != uri);
    notes
}

/// `notes` cleared, keeping the pinned ones.
fn cleared(mut notes: Vec<Entry>) -> Vec<Entry> {
    notes.retain(|(_, pinned)| *pinned);
    notes
}

/// Forget one note.
pub(super) fn forget(uri: &str) {
    store(without(entries(), uri));
}

/// Forget every note that is not pinned.
pub(super) fn clear() {
    store(cleared(entries()));
}

fn persist(notes: &[Entry]) -> std::io::Result<()> {
    let path = path();
    std::fs::create_dir_all(path.parent().unwrap())?;
    gio::File::for_path(path)
        .replace_contents(
            &serde_json::to_vec(notes)?,
            None,
            false,
            gio::FileCreateFlags::PRIVATE,
            gio::Cancellable::NONE,
        )
        .map_err(std::io::Error::other)?;
    Ok(())
}

/// Recent notes, most recent (and pinned) first.
pub(super) fn files() -> Vec<gio::File> {
    let model = model();
    (0..model.n_items())
        .filter_map(|i| model.item(i).and_downcast::<glib::BoxedAnyObject>())
        .map(|note| gio::File::for_uri(&note.borrow::<Entry>().0))
        .collect()
}

pub(super) fn remember(file: &gio::File) {
    if file.is_native() && !is_scratch(&file.uri()) {
        replace(&file.uri(), false);
    }
}

pub(super) fn panel(open: impl Fn(gio::File) + 'static) -> gtk::Box {
    let model = model();
    let factory = gtk::SignalListItemFactory::new();
    let open = Rc::new(open);
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        row.add_css_class("recent-row");
        let label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        let file = gtk::Button::builder().child(&label).hexpand(true).build();
        file.add_css_class("recent-file");
        let target = item.downgrade();
        let open = open.clone();
        file.connect_clicked(move |_| {
            if let Some(note) = target.upgrade().and_then(|item| entry(&item)) {
                open(gio::File::for_uri(&note.borrow::<Entry>().0));
            }
        });
        let pin = chrome::action_button("smd-pin-symbolic", tr("Pin note"));
        pin.add_css_class("recent-pin");
        let target = item.downgrade();
        pin.connect_clicked(move |_| {
            if let Some(note) = target.upgrade().and_then(|item| entry(&item)) {
                let uri = note.borrow::<Entry>().0.clone();
                replace(&uri, true);
            }
        });
        let remove = chrome::action_button("smd-close-symbolic", tr("Remove from recent"));
        remove.add_css_class("recent-remove");
        let target = item.downgrade();
        remove.connect_clicked(move |_| {
            if let Some(note) = target.upgrade().and_then(|item| entry(&item)) {
                let uri = note.borrow::<Entry>().0.clone();
                forget(&uri);
            }
        });
        row.append(&file);
        row.append(&pin);
        row.append(&remove);
        row_menu(&row, item);
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(note) = entry(item) else { return };
        let data = note.borrow::<Entry>();
        let file = gio::File::for_uri(&data.0);
        let row = item.child().unwrap();
        let button = row.first_child().and_downcast::<gtk::Button>().unwrap();
        let label = button.child().and_downcast::<gtk::Label>().unwrap();
        let name = file.basename().unwrap_or_default();
        // The folder follows in a quieter tone, so two notes with the same
        // name (DC.md in two courses) can be told apart.
        let folder = file
            .parent()
            .and_then(|parent| parent.basename())
            .map(|folder| folder.to_string_lossy().into_owned())
            .unwrap_or_default();
        label.set_markup(&format!(
            "{}<span alpha=\"55%\" size=\"88%\">  {}</span>",
            glib::markup_escape_text(&name.to_string_lossy()),
            glib::markup_escape_text(&folder)
        ));
        crate::glass::tip(&button, &file.parse_name());
        let pin = button.next_sibling().and_downcast::<gtk::Button>().unwrap();
        let action = if data.1 { tr("Unpin note") } else { tr("Pin note") };
        crate::glass::tip(&pin, action);
        pin.update_property(&[gtk::accessible::Property::Label(action)]);
        if data.1 {
            pin.add_css_class("pinned");
        } else {
            pin.remove_css_class("pinned");
        }
    });
    let list = gtk::ListView::new(
        Some(gtk::NoSelection::new(Some(model.clone()))),
        Some(factory),
    );
    list.add_css_class("recent-list");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(240)
        .build();
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
    panel.add_css_class("recent-notes");
    let title = gtk::Label::builder()
        .label(tr("Recent notes"))
        .xalign(0.0)
        .build();
    title.add_css_class("recent-title");
    title.set_hexpand(true);
    let clear_all = gtk::Button::with_label(tr("Clear"));
    clear_all.add_css_class("recent-clear");
    crate::glass::tip(&clear_all, tr("Clear recent notes (pinned notes stay)"));
    clear_all.update_property(&[gtk::accessible::Property::Label(tr("Clear recent notes"))]);
    clear_all.connect_clicked(|_| clear());
    // Only unpinned notes clear; with none left the button rests.
    clear_all.set_sensitive(entries().iter().any(|(_, pinned)| !pinned));
    let button = clear_all.downgrade();
    model.connect_items_changed(move |_, _, _, _| {
        if let Some(button) = button.upgrade() {
            button.set_sensitive(entries().iter().any(|(_, pinned)| !pinned));
        }
    });
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    header.append(&title);
    header.append(&clear_all);
    panel.append(&header);
    panel.append(&scroll);
    model
        .bind_property("n-items", &panel, "visible")
        .transform_to(|_, count: u32| Some(count > 0))
        .sync_create()
        .build();
    panel
}

/// Right-click on a recent note: open, pin, remove, or clear the list.
fn row_menu(row: &gtk::Box, item: &gtk::ListItem) {
    let click = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
    let target = item.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let (Some(row), Some(note)) = (gesture.widget(), target.upgrade().and_then(|item| entry(&item))) else {
            return;
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let (uri, pinned) = note.borrow::<Entry>().clone();
        let actions = gio::SimpleActionGroup::new();
        let add = |name: &str, run: Box<dyn Fn()>| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(move |_, _| run());
            actions.add_action(&action);
        };
        let file = row.first_child().and_downcast::<gtk::Button>();
        add("open", Box::new(move || {
            if let Some(file) = &file {
                file.emit_clicked();
            }
        }));
        let pin_uri = uri.clone();
        add("pin", Box::new(move || replace(&pin_uri, true)));
        add("remove", Box::new(move || forget(&uri)));
        add("clear", Box::new(clear));
        row.insert_action_group("recent", Some(&actions));
        let menu = gio::Menu::new();
        let first = gio::Menu::new();
        first.append(Some(tr("Open note")), Some("recent.open"));
        first.append(Some(if pinned { tr("Unpin note") } else { tr("Pin note") }), Some("recent.pin"));
        menu.append_section(None, &first);
        let manage = gio::Menu::new();
        manage.append(Some(tr("Remove from recent")), Some("recent.remove"));
        manage.append(Some(tr("Clear recent notes")), Some("recent.clear"));
        menu.append_section(None, &manage);
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.add_css_class("note-context-menu");
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_parent(&row);
        crate::glass::frost(&popover, 19.0, "surface-low");
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
    });
    row.add_controller(click);
}

fn entry(item: &gtk::ListItem) -> Option<glib::BoxedAnyObject> {
    item.item().and_downcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_files_are_not_recent_notes() {
        let home = glib::home_dir();
        let uri = |path: PathBuf| gio::File::for_path(path).uri().to_string();
        assert!(is_scratch(&uri(home.join("Notes/Signals.md.tmp"))));
        assert!(is_scratch(&uri(home.join("Notes/.goutputstream-ABC123"))));
        assert!(is_scratch(&uri(std::env::temp_dir().join("note.md"))));
        assert!(is_scratch(&uri(PathBuf::from("/tmp/x/IML.smd"))));
        assert!(!is_scratch(&uri(home.join("Notes/Signals.md"))));
        assert!(!is_scratch(&uri(home.join("Notes/tmp notes.md"))));
        assert!(path().starts_with(std::env::temp_dir()), "tests must not use the real list");
    }

    fn notes(list: &[(&str, bool)]) -> Vec<Entry> {
        list.iter().map(|(uri, pinned)| (uri.to_string(), *pinned)).collect()
    }

    #[test]
    fn opening_moves_a_note_to_the_front_of_the_unpinned_notes() {
        let list = notes(&[("p", true), ("a", false), ("b", false)]);
        assert_eq!(touched(list.clone(), "b", false).unwrap(), notes(&[("p", true), ("b", false), ("a", false)]));
        assert_eq!(touched(list.clone(), "a", false), None);
        assert_eq!(touched(list, "new", false).unwrap()[1].0, "new");
    }

    #[test]
    fn pinning_toggles_and_keeps_pinned_notes_first() {
        let list = notes(&[("p", true), ("a", false), ("b", false)]);
        assert_eq!(touched(list.clone(), "b", true).unwrap(), notes(&[("p", true), ("b", true), ("a", false)]));
        assert_eq!(touched(list, "p", true).unwrap(), notes(&[("p", false), ("a", false), ("b", false)]));
    }

    #[test]
    fn the_list_holds_at_most_the_limit() {
        let mut list = Vec::new();
        for index in 0..LIMIT + 5 {
            list = touched(list, &index.to_string(), false).unwrap();
        }
        assert_eq!(list.len(), LIMIT);
        assert_eq!(list[0].0, (LIMIT + 4).to_string());
    }

    #[test]
    fn removing_and_clearing_keep_the_rest() {
        let list = notes(&[("p", true), ("a", false), ("b", false)]);
        assert_eq!(without(list.clone(), "a"), notes(&[("p", true), ("b", false)]));
        assert_eq!(without(list.clone(), "missing"), list);
        assert_eq!(cleared(list), notes(&[("p", true)]));
        assert!(cleared(Vec::new()).is_empty());
    }
}
