use crate::{chrome, recent, workspace, DocumentWindow};
use crate::i18n::tr;
use gtk::{gdk, gio, glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Instant,
};

thread_local! {
    static WINDOWS: RefCell<Vec<Weak<Window>>> = const { RefCell::new(Vec::new()) };
    static NEXT_TAB: Cell<u64> = const { Cell::new(0) };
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
    /// The error dot a background tab wears while its note has an
    /// unresolved conflict with the file on disk.
    badge: gtk::Box,
    select: gtk::Button,
    place: String,
}

struct DraggedTab {
    host: Weak<Window>,
    id: u64,
}

impl DraggedTab {
    fn from_value(value: &glib::Value) -> Option<(Rc<Window>, u64)> {
        let value = value.get::<glib::BoxedAnyObject>().ok()?;
        let tab = value.try_borrow::<Self>().ok()?;
        Some((tab.host.upgrade()?, tab.id))
    }
}

/// One open tab as the agent bridge addresses it.
pub(super) struct AgentTab {
    pub(super) window: String,
    pub(super) id: String,
    pub(super) title: String,
    pub(super) active: bool,
    pub(super) document: Rc<DocumentWindow>,
    pub(super) host: Weak<Window>,
    tab: u64,
}

/// Every tab in every window, for Live Agent Access.
pub(super) fn agent_tabs() -> Vec<AgentTab> {
    WINDOWS.with(|registry| {
        registry
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .flat_map(|host| {
                let window = format!("w{:x}", Rc::as_ptr(&host) as usize & 0xffff_ffff);
                let visible = host.window.is_visible();
                host.tabs
                    .borrow()
                    .iter()
                    .map(|tab| AgentTab {
                        window: window.clone(),
                        id: format!("t{}", tab.id),
                        title: tab.title.clone(),
                        active: visible && host.active.get() == Some(tab.id),
                        document: tab.document.clone(),
                        host: Rc::downgrade(&host),
                        tab: tab.id,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

/// Bring an agent-addressed tab to the front.
pub(super) fn agent_activate(tab: &AgentTab) {
    if let Some(host) = tab.host.upgrade() {
        host.select(tab.tab, true);
        host.window.present();
    }
}

pub(super) fn open(
    app: &gtk::Application,
    file: &gio::File,
    location: Option<workspace::Location>,
) -> Option<Rc<Window>> {
    // A picture (an animated GIF, a diagram) opens in the viewer over the
    // current window instead of as a note.
    if let Some(path) = file.path().filter(|path| crate::links::is_picture_path(path)) {
        let host = active_host(app).or_else(|| {
            let host = Window::new(app);
            if host.new_untitled(true) {
                Some(host)
            } else {
                host.window.destroy();
                None
            }
        })?;
        host.window.present();
        crate::diagram_viewer::open_picture(&host.root, path);
        return Some(host);
    }
    if let Some(host) = active_host(app) {
        return host.add(file, location).then_some(host);
    }
    open_new(app, file, location)
}

/// The note window that is the app's active window.
fn active_host(app: &gtk::Application) -> Option<Rc<Window>> {
    let window = app.active_window();
    WINDOWS.with(|registry| {
        let mut known = registry.borrow_mut();
        known.retain(|candidate| candidate.strong_count() != 0);
        known
            .iter()
            .filter_map(Weak::upgrade)
            .find(|host| window.as_ref() == Some(host.window.upcast_ref()))
    })
}

/// Every open note, for saving reading positions.
pub(super) fn each_document(mut visit: impl FnMut(&DocumentWindow)) {
    WINDOWS.with(|registry| {
        for host in registry.borrow().iter().filter_map(Weak::upgrade) {
            for tab in host.tabs.borrow().iter() {
                visit(&tab.document);
            }
        }
    });
}

/// Each window's tabs (file, Untitled, unsaved text) and active index.
pub(super) fn session_windows() -> Vec<(Vec<(gio::File, bool, Option<String>)>, usize)> {
    WINDOWS.with(|registry| {
        registry
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|host| host.window.is_visible())
            .map(|host| {
                let tabs = host.tabs.borrow();
                let active = tabs
                    .iter()
                    .position(|tab| Some(tab.id) == host.active.get())
                    .unwrap_or(0);
                let entries = tabs
                    .iter()
                    .map(|tab| {
                        let document = &tab.document;
                        let draft = document.is_dirty().then(|| document.text().to_string());
                        (document.file.clone(), document.untitled.get(), draft)
                    })
                    .collect();
                (entries, active)
            })
            .collect()
    })
}

/// Reopen one window of a previous session.
pub(super) fn restore_window(
    app: &gtk::Application,
    tabs: Vec<crate::session::SavedTab>,
    active: usize,
) -> bool {
    let host = Window::new(app);
    let mut ids = Vec::new();
    for tab in tabs {
        if !tab.untitled && !tab.file.query_exists(gio::Cancellable::NONE) {
            continue;
        }
        if host.add(&tab.file, None) {
            if let Some(document) = host.selected_document() {
                if let Some(draft) = tab.draft {
                    document.apply_draft(&draft);
                }
            }
            ids.push(host.active.get());
        } else if tab.untitled {
            crate::session::forget_untitled(&tab.file);
        }
    }
    if ids.is_empty() {
        host.window.destroy();
        return false;
    }
    if let Some(Some(id)) = ids.get(active).or(ids.last()) {
        host.select(*id, false);
    }
    true
}

/// A new window holding one Untitled note, as Qt's startup and New window.
pub(super) fn open_untitled_window(app: &gtk::Application) {
    let host = Window::new(app);
    if !host.new_untitled(true) {
        host.window.destroy();
    }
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

thread_local! {
    /// Recently closed notes, newest last (Qt's "Reopen closed tab").
    static CLOSED: RefCell<Vec<gio::File>> = const { RefCell::new(Vec::new()) };
}

/// Whether "Reopen closed tab" has anything to reopen.
pub(super) fn has_closed() -> bool {
    CLOSED.with(|closed| !closed.borrow().is_empty())
}

impl Window {
    /// Reopen the most recently closed note that still exists.
    pub(super) fn reopen_closed(self: &Rc<Self>) -> bool {
        while let Some(file) = CLOSED.with(|closed| closed.borrow_mut().pop()) {
            if file.query_exists(gio::Cancellable::NONE) {
                return self.add(&file, None);
            }
        }
        false
    }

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

    /// Show the conflict dot on background tabs whose note changed on disk
    /// under unsaved edits; the active tab shows the banner instead.
    pub(super) fn refresh_conflict_badges(&self) {
        let Ok(tabs) = self.tabs.try_borrow() else { return };
        for tab in tabs.iter() {
            let conflicted = tab.document.conflicted();
            tab.badge.set_visible(conflicted && Some(tab.id) != self.active.get());
            if conflicted {
                tab.button.add_css_class("conflicted");
            } else {
                tab.button.remove_css_class("conflicted");
            }
            tab.select
                .update_property(&[gtk::accessible::Property::Description(&tab_tip(&tab.place, conflicted))]);
        }
    }

    pub(super) fn is_active(&self, document: &DocumentWindow) -> bool {
        self.selected_document()
            .is_some_and(|active| std::ptr::eq(active.as_ref(), document))
    }

    fn new(app: &gtk::Application) -> Rc<Self> {
        Self::install(chrome::window(app, "Reze", 1100, 820))
    }

    fn install(window: gtk::ApplicationWindow) -> Rc<Self> {
        // Moved to another monitor (or made active there): the reading
        // text follows that screen's size (`fonts::screen_base`).
        window.connect_realize(|window| {
            if let Some(surface) = window.surface() {
                let rebase = |surface: &gdk::Surface| {
                    if let Some(fonts) = crate::fonts::ReadingFont::get() {
                        fonts.rebase(&surface.display());
                    }
                };
                surface.connect_enter_monitor(move |surface, _| rebase(surface));
            }
        });
        window.connect_map(|window| crate::memory::confirm_gpu_stack(window.upcast_ref()));
        window.connect_is_active_notify(|window| {
            if let (true, Some(fonts)) = (window.is_active(), crate::fonts::ReadingFont::get()) {
                fonts.rebase(&WidgetExt::display(window));
            }
        });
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
        let add = chrome::action_button("smd-add-symbolic", tr("New note"));
        add.add_css_class("icon-button");
        add.add_css_class("tab-add");
        row.append(&add);
        let strip = gtk::ScrolledWindow::builder()
            .child(&row)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        scroll_sideways(&strip);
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
            tabs: RefCell::new(Vec::new()),
        });
        WINDOWS.with(|known| known.borrow_mut().push(Rc::downgrade(&host)));
        // Back in the window: notes another program changed reload (or say so).
        let weak = Rc::downgrade(&host);
        host.window.connect_is_active_notify(move |window| {
            if let (true, Some(host)) = (window.is_active(), weak.upgrade()) {
                let documents: Vec<_> = host.tabs.borrow().iter().map(|tab| tab.document.clone()).collect();
                for document in documents {
                    document.check_disk();
                }
            }
        });
        crate::session::thaw();
        host.connect_tab_drops(&row);

        let target = Rc::downgrade(&host);
        add.connect_clicked(move |_| {
            if let Some(host) = target.upgrade() {
                host.new_untitled(false);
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
        // Tab shortcuts (Settings → Keyboard shortcuts binds their keys).
        let simple: [(&str, fn(&Rc<Window>)); 7] = [
            ("close-tab", |host| {
                if let Some(id) = host.active.get() {
                    host.close_tab(id);
                }
            }),
            ("close-window", |host| host.window.close()),
            ("next-tab", |host| host.cycle(false)),
            ("previous-tab", |host| host.cycle(true)),
            ("move-tab-left", |host| host.shift_active(-1)),
            ("move-tab-right", |host| host.shift_active(1)),
            ("detach-tab", |host| {
                if let Some(id) = host.active.get() {
                    host.detach_tab(id);
                }
            }),
        ];
        for (name, run) in simple {
            let action = gio::SimpleAction::new(name, None);
            let target = Rc::downgrade(&host);
            action.connect_activate(move |_, _| {
                if let Some(host) = target.upgrade().filter(|host| !chrome::modal_open(&host.root)) {
                    run(&host);
                }
            });
            host.window.add_action(&action);
        }
        let tab = gio::SimpleAction::new("tab", Some(glib::VariantTy::INT32));
        let target = Rc::downgrade(&host);
        tab.connect_activate(move |_, value| {
            let Some(host) = target.upgrade().filter(|host| !chrome::modal_open(&host.root)) else { return };
            let Some(number) = value.and_then(|value| value.get::<i32>()) else { return };
            // While writing, Ctrl+1…6 set the heading level, as Obsidian.
            if (1..=6).contains(&number)
                && host.selected_document().is_some_and(|document| crate::editing::heading(&document, number as usize))
            {
                return;
            }
            let id = host.tabs.borrow().get((number - 1).max(0) as usize).map(|tab| tab.id);
            if let Some(id) = id {
                host.select(id, true);
            }
        });
        host.window.add_action(&tab);
        let target = Rc::downgrade(&host);
        host.window.connect_fullscreened_notify(move |window| {
            crate::appearance::Skin::set_fullscreen(window.is_fullscreen());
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
        keys.connect_key_pressed(move |_, key, _, modifiers| {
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
            // Ctrl+C (and Ctrl+Insert) copy the note's selection wherever
            // focus is, with a brief "Copied".
            let control = modifiers & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK)
                == gdk::ModifierType::CONTROL_MASK;
            if control && matches!(key.to_lower(), gdk::Key::c | gdk::Key::Insert | gdk::Key::KP_Insert) {
                let window: &gtk::Window = host.window.upcast_ref();
                if host.selected_document().is_some_and(|document| document.copy_selection(window)) {
                    return glib::Propagation::Stop;
                }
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
                let last = host
                    .window
                    .application()
                    .is_none_or(|app| app.windows().len() <= 1);
                crate::session::flush(last);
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

    /// Qt's "New note": an unsaved Untitled tab. A `placeholder` gives way to
    /// the next note opened while it is still untouched.
    pub(super) fn new_untitled(self: &Rc<Self>, placeholder: bool) -> bool {
        let file = crate::session::untitled_file();
        if !self.add(&file, None) {
            crate::session::forget_untitled(&file);
            return false;
        }
        if let Some(document) = self.selected_document() {
            document.placeholder.set(placeholder);
        }
        true
    }

    /// Swap a just-saved Untitled tab for the note it was saved as, in place.
    pub(super) fn replace_untitled(self: &Rc<Self>, document: &DocumentWindow, file: &gio::File) {
        let old = self
            .tabs
            .borrow()
            .iter()
            .position(|tab| std::ptr::eq(tab.document.as_ref(), document))
            .map(|index| (index, self.tabs.borrow()[index].id));
        if !self.add(file, None) {
            return;
        }
        // Keep writing in the same mode.
        let _ = WidgetExt::activate_action(
            &self.window,
            &format!("note.mode-{}", document.mode_name()),
            None,
        );
        crate::session::forget_untitled(&document.file);
        if let Some((index, id)) = old {
            if let Some(new) = self.active.get() {
                self.reorder(new, index);
            }
            self.take_tab(id);
        }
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
            document.notify(tr("This match changed. Search again for its current location."));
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
            || tr("Untitled").into(),
            |path| path.to_string_lossy().into_owned(),
        );
        let location = location.or_else(|| file.parent().map(workspace::Location::new));
        let (document, header, page, actions) = match DocumentWindow::create(self, file, location) {
            Ok(view) => view,
            Err(error) => {
                if self.tabs.borrow().is_empty() {
                    if let Some(app) = self.window.application() {
                        crate::show_error(&app, tr("Could not open note"), &error);
                    }
                } else {
                    chrome::toast(
                        &self.root,
                        &trf!("Could not open {title}. {error}", title = title, error = error),
                        None::<(&str, fn())>,
                    );
                }
                return false;
            }
        };
        let id = NEXT_TAB.with(|next| next.replace(next.get() + 1));
        let label = gtk::Label::builder()
            .label(&title)
            .max_width_chars(30)
            // With many tabs the strip scrolls instead of squeezing every
            // title down to "…": short names stay whole, long ones keep a
            // readable stem.
            .width_chars(if title.chars().count() > 24 { 20 } else { -1 })
            .ellipsize(if title.chars().count() > 24 {
                pango::EllipsizeMode::End
            } else {
                pango::EllipsizeMode::None
            })
            .xalign(0.5)
            .build();
        let place = file.path().map_or_else(|| title.clone(), |path| path.display().to_string());
        let badge = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        badge.add_css_class("tab-conflict-badge");
        badge.set_valign(gtk::Align::Center);
        badge.set_visible(false);
        let contents = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        contents.set_halign(gtk::Align::Center);
        contents.append(&label);
        contents.append(&badge);
        let select = gtk::Button::builder().child(&contents).build();
        select.add_css_class("tab-select");
        let (tip_document, tip_place) = (Rc::downgrade(&document), place.clone());
        crate::glass::hover_tip(&select, move || tab_tip(&tip_place, tip_document.upgrade().is_some_and(|document| document.conflicted())));
        let close = chrome::action_button("smd-close-symbolic", &trf!("Close {title}", title = title));
        close.add_css_class("tab-close");
        let button = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        button.add_css_class("note-tab");
        button.append(&select);
        button.append(&close);
        let target = Rc::downgrade(&document);
        select.connect_clicked(move |_| {
            if let Some(host) = target.upgrade().and_then(|document| document.host()) {
                host.select(id, true);
            }
        });
        Self::connect_tab_drag(&document, id, &select, &button);
        let target = Rc::downgrade(&document);
        close.connect_clicked(move |_| {
            if let Some(host) = target.upgrade().and_then(|document| document.host()) {
                host.close_tab(id);
            }
        });
        Self::connect_tab_menu(&document, id, &button);
        let before = self.tabs.borrow().len();
        self.mount(
            Tab {
                id,
                title,
                document,
                header,
                page,
                actions,
                button,
                badge,
                select,
                place,
            },
            before,
        );
        // An untouched startup Untitled note gives way to the note opened
        // after it, as Qt's startup placeholder.
        let placeholders: Vec<u64> = self
            .tabs
            .borrow()
            .iter()
            .filter(|tab| tab.id != id && tab.document.placeholder.get() && !tab.document.is_dirty())
            .map(|tab| tab.id)
            .collect();
        for placeholder in placeholders {
            self.remove(placeholder);
        }
        if let Some(document) = self.selected_document() {
            crate::session::restore_position(&document);
        }
        crate::session::schedule();
        self.window.present();
        if !crate::session::is_untitled(file) {
            recent::remember(file);
        }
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
        active_note_changed();
        crate::session::schedule();
        tab.document
            .set_study(self.window.is_fullscreen(), self.sidebar_open.get());
        self.window.set_title(Some(&tab.title));
        self.window.insert_action_group("note", Some(&tab.actions));
        self.headers.set_visible_child(&tab.header);
        self.documents.set_visible_child(&tab.page);
        let shown = tab.document.clone();
        glib::idle_add_local_once(move || shown.focus_view());
        let strip = self.strip.downgrade();
        let shown = tab.button.downgrade();
        glib::idle_add_local_once(move || {
            if let (Some(strip), Some(shown)) = (strip.upgrade(), shown.upgrade()) {
                reveal_tab(&strip, shown.upcast_ref());
            }
        });
        for candidate in tabs.iter() {
            if candidate.id == id {
                candidate.button.add_css_class("selected");
            } else {
                candidate.button.remove_css_class("selected");
            }
        }
        drop(tabs);
        self.refresh_conflict_badges();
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

    /// Move the active tab one place left (-1) or right (1).
    fn shift_active(&self, step: isize) {
        let Some(id) = self.active.get() else { return };
        let (from, count) = {
            let tabs = self.tabs.borrow();
            let Some(from) = tabs.iter().position(|tab| tab.id == id) else { return };
            (from, tabs.len())
        };
        let to = from as isize + step;
        if to < 0 || to >= count as isize {
            return;
        }
        // `reorder` takes the slot to insert before, counted with the tab.
        let before = if step > 0 { to as usize + 1 } else { to as usize };
        if self.reorder(id, before) {
            crate::session::schedule();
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

    fn connect_tab_drag(
        document: &Rc<DocumentWindow>,
        id: u64,
        label: &gtk::Button,
        tab: &gtk::Box,
    ) {
        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::MOVE);
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = Rc::downgrade(document);
        drag.connect_prepare(move |_, _, _| {
            let document = target.upgrade()?;
            let host = document.host()?;
            if chrome::modal_open(&host.root) {
                return None;
            }
            let data = glib::BoxedAnyObject::new(DraggedTab {
                host: Rc::downgrade(&host),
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
        let target = Rc::downgrade(document);
        drag.connect_drag_cancel(move |_, _, reason| {
            // Dropped where no tab strip takes it: the tab becomes a window,
            // as in Chrome. Wayland compositors report a drop over a window
            // without a target as an error rather than "no target"; only
            // Escape keeps the tab where it was.
            if reason == gdk::DragCancelReason::UserCancelled {
                return false;
            }
            let target = target.clone();
            glib::idle_add_local_once(move || {
                if let Some(host) = target.upgrade().and_then(|document| document.host()) {
                    host.detach_tab(id);
                }
            });
            true
        });
        label.add_controller(drag);
    }

    fn connect_tab_menu(document: &Rc<DocumentWindow>, id: u64, tab: &gtk::Box) {
        let menu_click = gtk::GestureClick::new();
        menu_click.set_button(gdk::BUTTON_SECONDARY);
        let target = Rc::downgrade(document);
        menu_click.connect_released(move |gesture, _, x, y| {
            let Some(tab) = gesture.widget() else { return };
            let Some(document) = target.upgrade() else {
                return;
            };
            if document
                .host()
                .is_none_or(|host| chrome::modal_open(&host.root))
            {
                return;
            }
            let popover = gtk::Popover::new();
            popover.add_css_class("tab-menu");
            popover.set_has_arrow(false);
            popover.set_parent(&tab);
            popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            let button = gtk::Button::with_label(tr("Move to new window"));
            button.add_css_class("pill");
            popover.set_child(Some(&button));
            crate::glass::frost(&popover, 18.0, "surface-low");
            popover.connect_closed(|popover| popover.unparent());
            let menu = popover.downgrade();
            let target = target.clone();
            button.connect_clicked(move |_| {
                if let Some(menu) = menu.upgrade() {
                    menu.popdown();
                }
                let target = target.clone();
                glib::idle_add_local_once(move || {
                    if let Some(host) = target.upgrade().and_then(|document| document.host()) {
                        host.detach_tab(id);
                    }
                });
            });
            popover.popup();
        });
        tab.add_controller(menu_click);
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
            let Some((source, id)) = DraggedTab::from_value(value) else {
                return false;
            };
            let before = host.tab_index_at(&row, x as f32);
            if Rc::ptr_eq(&source, &host) {
                return host.reorder(id, before);
            }
            let target = Rc::downgrade(&host);
            let origin = Rc::downgrade(&source);
            glib::idle_add_local_once(move || {
                if let (Some(source), Some(destination)) = (origin.upgrade(), target.upgrade()) {
                    if source.transfer_tab(id, &destination, before) {
                        source.finish_transfer(&destination);
                    }
                }
            });
            true
        });
        row.add_controller(drop);
    }

    fn tab_index_at(&self, row: &gtk::Widget, x: f32) -> usize {
        let tabs = self.tabs.borrow();
        let right_to_left = row.direction() == gtk::TextDirection::Rtl;
        tabs.iter()
            .position(|tab| {
                tab.button.compute_bounds(row).is_some_and(|bounds| {
                    let middle = bounds.x() + bounds.width() / 2.0;
                    if right_to_left {
                        x > middle
                    } else {
                        x < middle
                    }
                })
            })
            .unwrap_or(tabs.len())
    }

    fn reorder(&self, id: u64, before: usize) -> bool {
        let mut tabs = self.tabs.borrow_mut();
        let Some(from) = tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let to = before - usize::from(from < before);
        if from != to {
            let tab = tabs.remove(from);
            let previous = to.checked_sub(1).map(|i| &tabs[i].button);
            self.items.reorder_child_after(&tab.button, previous);
            tabs.insert(to, tab);
        }
        true
    }

    fn mount(self: &Rc<Self>, tab: Tab, before: usize) {
        let id = tab.id;
        tab.document.owner.replace(Rc::downgrade(self));
        let mut tabs = self.tabs.borrow_mut();
        let index = before.min(tabs.len());
        let previous = index.checked_sub(1).map(|i| &tabs[i].button);
        self.items.insert_child_after(&tab.button, previous);
        self.headers.add_child(&tab.header);
        self.documents.add_child(&tab.page);
        tabs.insert(index, tab);
        drop(tabs);
        self.select(id, false);
    }

    fn detach_tab(self: &Rc<Self>, id: u64) {
        // A window's only tab is already a window of its own.
        if self.movable_tab(id).is_none() || self.tabs.borrow().len() < 2 {
            return;
        }
        let target = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let placement = crate::tab_placement::Placement::at_pointer().await;
            if let Some(source) = target.upgrade() {
                source.detach_at(id, placement);
            }
        });
    }

    fn detach_at(self: &Rc<Self>, id: u64, placement: Option<crate::tab_placement::Placement>) {
        let Some(app) = self.window.application() else {
            return;
        };
        let destination = Window::new(&app);
        if self.transfer_tab(id, &destination, 0) {
            if let Some(placement) = placement {
                placement.place(&destination.window);
            }
            self.finish_transfer(&destination);
        } else {
            destination.window.destroy();
        }
    }

    fn movable_tab(&self, id: u64) -> Option<Rc<DocumentWindow>> {
        if chrome::modal_open(&self.root) {
            return None;
        }
        self.tabs
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.document.clone())
            .filter(|doc| {
                !(doc.saving.get() || doc.exporting.get() || doc.export_dialog_open.get())
            })
    }

    fn transfer_tab(self: &Rc<Self>, id: u64, destination: &Rc<Self>, before: usize) -> bool {
        let Some(document) = self.movable_tab(id) else {
            return false;
        };
        if chrome::modal_open(&destination.root) {
            return false;
        }
        if destination
            .tabs
            .borrow()
            .iter()
            .any(|tab| tab.document.file.equal(&document.file))
        {
            document.notify(tr("This note is already open in the destination window."));
            return false;
        }
        let Some(tab) = self.take_tab(id) else {
            return false;
        };
        destination.mount(tab, before);
        true
    }

    fn finish_transfer(&self, destination: &Window) {
        destination.window.present();
        if self.tabs.borrow().is_empty() {
            self.window.close();
        }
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
            document.notify(tr("Finishing save…"));
        } else if document.exporting.get() {
            document.notify(tr("Finish or cancel the PDF export before closing."));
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
        let closing = self
            .tabs
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.document.file.clone());
        if let Some(file) = closing.filter(|file| !crate::session::is_untitled(file)) {
            CLOSED.with(|closed| {
                let mut closed = closed.borrow_mut();
                closed.retain(|known: &gio::File| !known.equal(&file));
                closed.push(file);
                let excess = closed.len().saturating_sub(20);
                closed.drain(..excess);
            });
        }
        let probes = crate::memory::debugging().then(|| {
            self.tabs.borrow().iter().find(|tab| tab.id == id).map(|tab| closed_probes(tab))
        }).flatten();
        if self.take_tab(id).is_some() {
            if let Some((name, parts)) = probes {
                crate::memory::watch_closed(name, parts);
            }
            crate::memory::trim_soon();
            if self.tabs.borrow().is_empty() {
                self.window.close();
            }
        }
    }

    fn take_tab(&self, id: u64) -> Option<Tab> {
        let (tab, next) = {
            let mut tabs = self.tabs.borrow_mut();
            let index = tabs.iter().position(|tab| tab.id == id)?;
            let removed = tabs.remove(index);
            let next = tabs.get(index).or_else(|| tabs.last()).map(|tab| tab.id);
            (removed, next)
        };
        self.items.remove(&tab.button);
        self.headers.remove(&tab.header);
        self.documents.remove(&tab.page);
        crate::session::schedule();
        if self.active.get() == Some(id) {
            self.active.set(None);
            if let Some(next) = next {
                self.select(next, false);
            } else {
                self.window
                    .insert_action_group("note", gio::ActionGroup::NONE);
            }
        }
        Some(tab)
    }
}

/// Liveness probes for the parts of a closing tab (`SUPERMD_DEBUG_MEMORY`).
fn closed_probes(tab: &Tab) -> (String, Vec<(&'static str, Box<dyn Fn() -> bool>)>) {
    use crate::memory::probe;
    let document = &tab.document;
    let weak = Rc::downgrade(document);
    let mut parts: Vec<(&'static str, Box<dyn Fn() -> bool>)> = vec![
        ("document", Box::new(move || weak.upgrade().is_some())),
        ("reader", probe(&document.preview)),
        ("editor", probe(&document.editor)),
        ("source buffer", probe(&document.source)),
        ("reader buffer", probe(&document.preview.buffer())),
        ("page", probe(&tab.page)),
        ("header", probe(&tab.header)),
        ("actions", probe(&tab.actions)),
    ];
    if let Some(graphics) = document.graphics.borrow().as_ref() {
        let weak = Rc::downgrade(graphics);
        parts.push(("graphics", Box::new(move || weak.upgrade().is_some())));
    }
    if let Some(projection) = document.projection.get() {
        let weak = Rc::downgrade(projection);
        parts.push(("projection", Box::new(move || weak.upgrade().is_some())));
    }
    let live = Rc::downgrade(&document.live);
    parts.push(("live editor", Box::new(move || live.upgrade().is_some())));
    let outline = Rc::downgrade(&document.outline);
    parts.push(("outline", Box::new(move || outline.upgrade().is_some())));
    (tab.title.clone(), parts)
}

/// The tab strip's hover tip: where the note lives, and a conflict with
/// the file on disk when there is one.
fn tab_tip(place: &str, conflicted: bool) -> String {
    if conflicted {
        format!("{}\n{place}", tr("Changed on disk while you were editing. Open the tab to reload or keep your version."))
    } else {
        place.to_owned()
    }
}

/// A mouse wheel turned over an overflowing tab strip scrolls it sideways
/// (GTK only maps Shift+wheel there); touchpads keep their own sideways
/// swipes.
fn scroll_sideways(strip: &gtk::ScrolledWindow) {
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    wheel.connect_scroll(|controller, dx, dy| {
        let Some(strip) = controller.widget().and_downcast::<gtk::ScrolledWindow>() else {
            return glib::Propagation::Proceed;
        };
        if dx.abs() >= dy.abs() || !crate::wide::overflows(&strip) {
            return glib::Propagation::Proceed;
        }
        scroll_strip(&strip, dy, controller.unit());
        glib::Propagation::Stop
    });
    strip.add_controller(wheel);
}

/// Move the strip by a vertical wheel delta (down and up go right and left).
fn scroll_strip(strip: &gtk::ScrolledWindow, dy: f64, unit: gdk::ScrollUnit) {
    let adjustment = strip.hadjustment();
    let step = match unit {
        gdk::ScrollUnit::Surface => dy,
        _ => dy * (adjustment.page_size() / 3.0).clamp(60.0, 240.0),
    };
    let end = adjustment.upper() - adjustment.page_size();
    adjustment.set_value((adjustment.value() + step).clamp(adjustment.lower(), end));
}

/// Scrolls the tab strip just enough to show the selected tab.
fn reveal_tab(strip: &gtk::ScrolledWindow, tab: &gtk::Widget) {
    let Some(bounds) = tab.compute_bounds(strip) else { return };
    let adjustment = strip.hadjustment();
    let (left, right) = (bounds.x() as f64, (bounds.x() + bounds.width()) as f64);
    let page = adjustment.page_size();
    let value = adjustment.value();
    if left < 0.0 {
        adjustment.set_value(value + left - 16.0);
    } else if right > page {
        adjustment.set_value(value + right - page + 16.0);
    }
}

// Callbacks run when the active note (or its file) changes, instead of
// anyone polling for it. A callback returning false is dropped.
thread_local! {
    static ACTIVE_WATCHERS: std::cell::RefCell<Vec<Box<dyn Fn() -> bool>>> = Default::default();
}

pub(crate) fn on_active_note_changed(watch: impl Fn() -> bool + 'static) {
    ACTIVE_WATCHERS.with(|watchers| watchers.borrow_mut().push(Box::new(watch)));
}

/// Runs the watchers once the current event is done (tab state settled).
pub(crate) fn active_note_changed() {
    glib::idle_add_local_once(|| {
        let watchers = ACTIVE_WATCHERS.with(|watchers| std::mem::take(&mut *watchers.borrow_mut()));
        let kept: Vec<_> = watchers.into_iter().filter(|watch| watch()).collect();
        ACTIVE_WATCHERS.with(|watchers| {
            let mut current = watchers.borrow_mut();
            let added = std::mem::take(&mut *current);
            *current = kept;
            current.extend(added);
        });
    });
}


#[cfg(test)]
mod tests {
    use super::*;

    #[gtk::test]
    fn a_vertical_wheel_scrolls_the_tab_strip_sideways() {
        let strip = gtk::ScrolledWindow::new();
        strip.hadjustment().configure(0.0, 0.0, 1000.0, 10.0, 100.0, 300.0);
        // A wheel notch down moves right, up moves back; never past the ends.
        scroll_strip(&strip, 1.0, gdk::ScrollUnit::Wheel);
        assert_eq!(strip.hadjustment().value(), 100.0);
        scroll_strip(&strip, -3.0, gdk::ScrollUnit::Wheel);
        assert_eq!(strip.hadjustment().value(), 0.0);
        scroll_strip(&strip, 5000.0, gdk::ScrollUnit::Surface);
        assert_eq!(strip.hadjustment().value(), 700.0);
    }

    #[test]
    fn a_conflicted_tab_says_so_in_its_tip() {
        assert_eq!(tab_tip("/notes/a.md", false), "/notes/a.md");
        let tip = tab_tip("/notes/a.md", true);
        assert!(tip.starts_with("Changed on disk") && tip.ends_with("\n/notes/a.md"), "{tip}");
    }
}
