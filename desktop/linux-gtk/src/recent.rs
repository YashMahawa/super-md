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
    glib::user_config_dir().join("super-md/native-gtk-recent.json")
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
            for entry in entries.into_iter().take(LIMIT) {
                model.append(&glib::BoxedAnyObject::new(entry));
            }
            model
        })
        .clone()
    })
}

fn replace(uri: &str, pin: bool) {
    let model = model();
    let objects: Vec<_> = (0..model.n_items())
        .filter_map(|i| model.item(i).and_downcast::<glib::BoxedAnyObject>())
        .collect();
    let mut notes: Vec<_> = objects
        .iter()
        .map(|note| note.borrow::<Entry>().clone())
        .collect();
    let position = notes.iter().position(|(file, _)| file == uri);
    let pinned = notes.iter().take_while(|(_, pinned)| *pinned).count();
    if !pin && (position.is_some_and(|i| i <= pinned) || pinned == LIMIT) {
        return;
    }
    let mut note = position.map_or_else(|| (uri.to_owned(), false), |i| notes.remove(i));
    if pin {
        note.1 = !note.1;
    }
    let first_unpinned = notes.partition_point(|(_, pinned)| *pinned);
    notes.insert(first_unpinned, note);
    notes.truncate(LIMIT);
    if let Err(error) = persist(&notes) {
        eprintln!("Could not save recent notes: {error}");
    }
    let rows: Vec<_> = notes.into_iter().map(glib::BoxedAnyObject::new).collect();
    model.splice(0, model.n_items(), &rows);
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
    if file.is_native() {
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
        row.append(&file);
        row.append(&pin);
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
        button.set_tooltip_text(Some(&file.parse_name()));
        let pin = row.last_child().and_downcast::<gtk::Button>().unwrap();
        let action = if data.1 { tr("Unpin note") } else { tr("Pin note") };
        pin.set_tooltip_text(Some(action));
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
    panel.append(&title);
    panel.append(&scroll);
    model
        .bind_property("n-items", &panel, "visible")
        .transform_to(|_, count: u32| Some(count > 0))
        .sync_create()
        .build();
    panel
}

fn entry(item: &gtk::ListItem) -> Option<glib::BoxedAnyObject> {
    item.item().and_downcast()
}
