use crate::{chrome, recent, workspace, DocumentWindow};
use gtk::{gdk, gio, glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Instant,
};

thread_local! {
    static WINDOWS: RefCell<Vec<Weak<Window>>> = const { RefCell::new(Vec::new()) };
}

pub(super) struct Window {
    pub(super) window: gtk::ApplicationWindow,
    pub(super) root: gtk::Overlay,
    headers: gtk::Stack,
    documents: gtk::Stack,
    strip: gtk::ScrolledWindow,
    items: gtk::Box,
    active: Cell<Option<u64>>,
    pub(super) sidebar_open: Cell<bool>,
    next: Cell<u64>,
    tabs: RefCell<Vec<Tab>>,
}

struct Tab {
    id: u64,
    title: String,
    document: Rc<DocumentWindow>,
    header: gtk::WindowHandle,
    page: gtk::Box,
    actions: gio::SimpleActionGroup,
    button: gtk::Box,
}

struct DraggedTab {
    host: Weak<Window>,
    id: u64,
}

pub(super) fn open(
    app: &gtk::Application,
    file: &gio::File,
    location: Option<workspace::Location>,
) -> Option<Rc<Window>> {
    let window = app.active_window();
    let host = WINDOWS.with(|registry| {
        let mut known = registry.borrow_mut();
        known.retain(|candidate| candidate.strong_count() != 0);
        known
            .iter()
            .filter_map(Weak::upgrade)
            .find(|host| window.as_ref() == Some(host.window.upcast_ref()))
    });
    if let Some(host) = host {
        return host.add(file, location).then_some(host);
    }
    open_new(app, file, location)
}

pub(super) fn open_new(
    app: &gtk::Application,
    file: &gio::File,
    location: Option<workspace::Location>,
) -> Option<Rc<Window>> {
    let host = Window::new(app);
    if host.add(file, location) {
        return Some(host);
    }
    host.window.destroy();
    None
}

impl Window {
    #[cfg(test)]
    pub(super) fn active_document(&self) -> Rc<DocumentWindow> {
        self.selected_document().unwrap()
    }

    pub(super) fn selected_document(&self) -> Option<Rc<DocumentWindow>> {
        self.tabs
            .borrow()
            .iter()
            .find(|tab| Some(tab.id) == self.active.get())
            .map(|tab| tab.document.clone())
    }

    pub(super) fn is_active(&self, document: &DocumentWindow) -> bool {
        self.selected_document()
            .is_some_and(|active| std::ptr::eq(active.as_ref(), document))
    }

    fn new(app: &gtk::Application) -> Rc<Self> {
        let window = chrome::window(app, "Super MD GTK", 1100, 820);
        let root = gtk::Overlay::new();
        let headers = gtk::Stack::new();
        headers.set_hhomogeneous(false);
        let documents = gtk::Stack::new();
        documents.set_hhomogeneous(false);
        documents.set_vhomogeneous(false);
        documents.set_vexpand(true);
        let items = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.add_css_class("tab-strip");
        row.append(&items);
        let add = chrome::action_button("smd-add-symbolic", "Open another note");
        add.add_css_class("icon-button");
        add.add_css_class("tab-add");
        row.append(&add);
        let strip = gtk::ScrolledWindow::builder()
            .child(&row)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layout.append(&headers);
        layout.append(&strip);
        layout.append(&documents);
        root.set_child(Some(&layout));
        window.set_child(Some(&root));
        let host = Rc::new(Self {
            window,
            root,
            headers,
            documents,
            strip,
            items,
            active: Cell::new(None),
            sidebar_open: Cell::new(false),
            next: Cell::new(0),
            tabs: RefCell::new(Vec::new()),
        });
        WINDOWS.with(|known| known.borrow_mut().push(Rc::downgrade(&host)));
        host.connect_tab_drops(&row);

        let target = Rc::downgrade(&host);
        add.connect_clicked(move |_| {
            if let Some(host) = target.upgrade() {
                host.choose_note();
            }
        });
        let target = Rc::downgrade(&host);
        let study = gio::SimpleAction::new("study", None);
        study.connect_activate(move |_, _| {
            if let Some(host) = target
                .upgrade()
                .filter(|host| !chrome::modal_open(&host.root))
            {
                if host.window.is_fullscreen() {
                    host.window.unfullscreen();
                } else {
                    host.window.fullscreen();
                }
            }
        });
        host.window.add_action(&study);
        let target = Rc::downgrade(&host);
        host.window.connect_fullscreened_notify(move |window| {
            if let Some(host) = target.upgrade() {
                host.headers.set_visible(!window.is_fullscreen());
                host.strip.set_visible(!window.is_fullscreen());
                for tab in host.tabs.borrow().iter() {
                    tab.document
                        .set_study(window.is_fullscreen(), host.sidebar_open.get());
                }
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = Rc::downgrade(&host);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(host) = target
                .upgrade()
                .filter(|host| !chrome::modal_open(&host.root))
            else {
                return glib::Propagation::Proceed;
            };
            if key == gdk::Key::Escape && host.window.is_fullscreen() {
                host.window.unfullscreen();
                return glib::Propagation::Stop;
            }
            if state.contains(gdk::ModifierType::CONTROL_MASK)
                && !state.contains(gdk::ModifierType::ALT_MASK)
            {
                match key {
                    gdk::Key::Tab | gdk::Key::ISO_Left_Tab => {
                        host.cycle(state.contains(gdk::ModifierType::SHIFT_MASK))
                    }
                    gdk::Key::Page_Down => host.cycle(false),
                    gdk::Key::Page_Up => host.cycle(true),
                    gdk::Key::w => {
                        if state.contains(gdk::ModifierType::SHIFT_MASK) {
                            host.window.close();
                        } else if let Some(id) = host.active.get() {
                            host.close_tab(id);
                        }
                    }
                    _ => {
                        let Some(digit @ '1'..='9') = key.to_unicode() else {
                            return glib::Propagation::Proceed;
                        };
                        let target = host
                            .tabs
                            .borrow()
                            .get((digit as u8 - b'1') as usize)
                            .map(|tab| tab.id);
                        if let Some(id) = target {
                            host.select(id, true);
                        }
                    }
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        host.window.add_controller(keys);
        let target = Rc::downgrade(&host);
        host.window.connect_close_request(move |_| {
            if let Some(host) = target.upgrade() {
                let guard = host
                    .tabs
                    .borrow()
                    .iter()
                    .find(|tab| {
                        tab.document.saving.get()
                            || tab.document.exporting.get()
                            || tab.document.is_dirty()
                    })
                    .map(|tab| tab.id);
                if let Some(id) = guard {
                    host.select(id, false);
                    host.close_tab(id);
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        // The GTK window owns the controller for its mapped lifetime.
        let controller = RefCell::new(Some(host.clone()));
        host.window.connect_unrealize(move |_| {
            controller.borrow_mut().take();
        });
        host
    }

    pub(super) fn choose_note(self: &Rc<Self>) {
        let target = Rc::downgrade(self);
        crate::pick_note(&self.window, move |file| {
            if let Some(host) = target.upgrade() {
                host.add(&file, None);
            }
        });
    }

    pub(super) fn search_snapshots(&self) -> Vec<(std::path::PathBuf, String)> {
        self.tabs
            .borrow()
            .iter()
            .filter_map(|tab| Some((tab.document.file.path()?, tab.document.text().into())))
            .collect()
    }

    pub(super) fn highlight_search_match(&self, span: std::ops::Range<i32>, expected: &str) {
        let Some(tab) = self
            .tabs
            .borrow()
            .iter()
            .find(|tab| Some(tab.id) == self.active.get())
            .map(|tab| (tab.document.clone(), tab.actions.clone()))
        else {
            return;
        };
        let (document, actions) = tab;
        let buffer = document.source.clone();
        let mut start = buffer.iter_at_offset(span.start);
        let end = buffer.iter_at_offset(span.end);
        if buffer.text(&start, &end, true).as_str() != expected {
            document.notify("This match changed. Search again for its current location.");
            return;
        }
        actions.activate_action("mode-source", None);
        buffer.select_range(&start, &end);
        document
            .editor
            .scroll_to_iter(&mut start, 0.12, true, 0.0, 0.22);
    }

    pub(super) fn add(
        self: &Rc<Self>,
        file: &gio::File,
        location: Option<workspace::Location>,
    ) -> bool {
        let start = Instant::now();
        let existing = self
            .tabs
            .borrow()
            .iter()
            .find(|tab| tab.document.file.equal(file))
            .map(|tab| tab.id);
        if let Some(id) = existing {
            self.select(id, false);
            self.window.present();
            recent::remember(file);
            return true;
        }
        let title = file.basename().map_or_else(
            || "Untitled".into(),
            |path| path.to_string_lossy().into_owned(),
        );
        let location = location.or_else(|| file.parent().map(workspace::Location::new));
        let (document, header, page, actions) = match DocumentWindow::create(self, file, location) {
            Ok(view) => view,
            Err(error) => {
                if self.tabs.borrow().is_empty() {
                    if let Some(app) = self.window.application() {
                        crate::show_error(&app, "Could not open note", &error);
                    }
                } else {
                    chrome::toast(
                        &self.root,
                        &format!("Could not open {title}. {error}"),
                        None::<(&str, fn())>,
                    );
                }
                return false;
            }
        };
        let id = self.next.get();
        self.next.set(id + 1);
        let label = gtk::Label::builder()
            .label(&title)
            .max_width_chars(30)
            .ellipsize(pango::EllipsizeMode::End)
            .xalign(0.0)
            .build();
        let select = gtk::Button::builder()
            .child(&label)
            .tooltip_text(&title)
            .build();
        select.add_css_class("tab-select");
        let close = chrome::action_button("smd-close-symbolic", &format!("Close {title}"));
        close.add_css_class("tab-close");
        let button = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        button.add_css_class("note-tab");
        button.append(&select);
        button.append(&close);
        let target = Rc::downgrade(self);
        select.connect_clicked(move |_| {
            if let Some(host) = target.upgrade() {
                host.select(id, true);
            }
        });
        self.connect_tab_drag(id, &select, &button);
        let target = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(host) = target.upgrade() {
                host.close_tab(id);
            }
        });
        self.items.append(&button);
        self.headers.add_child(&header);
        self.documents.add_child(&page);
        self.tabs.borrow_mut().push(Tab {
            id,
            title,
            document,
            header,
            page,
            actions,
            button,
        });
        self.select(id, false);
        self.window.present();
        recent::remember(file);
        if std::env::var_os("SUPERMD_TRACE_GRAPHICS").is_some() {
            eprintln!(
                "Prepared note {} in {:.2} ms",
                id,
                start.elapsed().as_secs_f64() * 1000.0
            );
        }
        true
    }

    fn select(&self, id: u64, clicked: bool) {
        if self.active.get() == Some(id) {
            return;
        }
        let start = Instant::now();
        let tabs = self.tabs.borrow();
        let Some(tab) = tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        self.active.set(Some(id));
        tab.document
            .set_study(self.window.is_fullscreen(), self.sidebar_open.get());
        self.window.set_title(Some(&tab.title));
        self.window.insert_action_group("note", Some(&tab.actions));
        self.headers.set_visible_child(&tab.header);
        self.documents.set_visible_child(&tab.page);
        for candidate in tabs.iter() {
            if candidate.id == id {
                candidate.button.add_css_class("selected");
            } else {
                candidate.button.remove_css_class("selected");
            }
        }
        if clicked && std::env::var_os("SUPERMD_TRACE_GRAPHICS").is_some() {
            self.root.add_tick_callback(move |_, _| {
                eprintln!(
                    "Selected tab {id}: next frame in {:.2} ms",
                    start.elapsed().as_secs_f64() * 1000.0
                );
                glib::ControlFlow::Break
            });
        }
    }

    fn cycle(&self, backwards: bool) {
        let target = {
            let tabs = self.tabs.borrow();
            let Some(index) = tabs
                .iter()
                .position(|tab| Some(tab.id) == self.active.get())
            else {
                return;
            };
            let step = if backwards { tabs.len() - 1 } else { 1 };
            tabs[(index + step) % tabs.len()].id
        };
        self.select(target, true);
    }

    fn connect_tab_drag(self: &Rc<Self>, id: u64, label: &gtk::Button, tab: &gtk::Box) {
        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::MOVE);
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = Rc::downgrade(self);
        drag.connect_prepare(move |_, _, _| {
            let host = target.upgrade()?;
            if chrome::modal_open(&host.root) {
                return None;
            }
            let data = glib::BoxedAnyObject::new(DraggedTab {
                host: target.clone(),
                id,
            });
            Some(gdk::ContentProvider::for_value(&data.to_value()))
        });
        let target = tab.downgrade();
        drag.connect_drag_begin(move |source, _| {
            if let Some(tab) = target.upgrade() {
                let icon = gtk::WidgetPaintable::new(Some(&tab));
                source.set_icon(Some(&icon), tab.width() / 2, tab.height() / 2);
            }
        });
        label.add_controller(drag);
    }

    fn connect_tab_drops(self: &Rc<Self>, row: &gtk::Box) {
        let drop = gtk::DropTarget::new(glib::BoxedAnyObject::static_type(), gdk::DragAction::MOVE);
        let target = Rc::downgrade(self);
        drop.connect_drop(move |drop, value, x, _| {
            let Some(host) = target
                .upgrade()
                .filter(|host| !chrome::modal_open(&host.root))
            else {
                return false;
            };
            let Some(row) = drop.widget() else {
                return false;
            };
            let Ok(value) = value.get::<glib::BoxedAnyObject>() else {
                return false;
            };
            let Ok(tab) = value.try_borrow::<DraggedTab>() else {
                return false;
            };
            if !tab
                .host
                .upgrade()
                .is_some_and(|source| Rc::ptr_eq(&source, &host))
            {
                return false;
            }
            host.reorder_at(tab.id, &row, x as f32)
        });
        row.add_controller(drop);
    }

    fn reorder_at(&self, id: u64, row: &gtk::Widget, x: f32) -> bool {
        let mut tabs = self.tabs.borrow_mut();
        let Some(from) = tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let before = tabs
            .iter()
            .position(|tab| {
                tab.button
                    .compute_bounds(row)
                    .is_some_and(|bounds| x < bounds.x() + bounds.width() / 2.0)
            })
            .unwrap_or(tabs.len());
        let to = before - usize::from(from < before);
        if from != to {
            let tab = tabs.remove(from);
            let previous = to.checked_sub(1).map(|i| &tabs[i].button);
            self.items.reorder_child_after(&tab.button, previous);
            tabs.insert(to, tab);
        }
        true
    }

    fn close_tab(self: &Rc<Self>, id: u64) {
        let document = self
            .tabs
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.document.clone());
        let Some(document) = document else { return };
        if document.saving.get() {
            document.notify("Finishing save…");
        } else if document.exporting.get() {
            document.notify("Finish or cancel the PDF export before closing.");
        } else if document.is_dirty() {
            self.select(id, false);
            let target = Rc::downgrade(self);
            document.confirm_close(move || {
                if let Some(host) = target.upgrade() {
                    host.remove(id);
                }
            });
        } else {
            self.remove(id);
        }
    }

    fn remove(&self, id: u64) {
        let (tab, next) = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(index) = tabs.iter().position(|tab| tab.id == id) else {
                return;
            };
            let removed = tabs.remove(index);
            let next = tabs.get(index).or_else(|| tabs.last()).map(|tab| tab.id);
            (removed, next)
        };
        self.items.remove(&tab.button);
        self.headers.remove(&tab.header);
        self.documents.remove(&tab.page);
        if self.active.get() == Some(id) {
            self.active.set(None);
            if let Some(next) = next {
                self.select(next, false);
            } else {
                self.window.close();
            }
        }
    }
}
