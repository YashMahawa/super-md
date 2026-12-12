#[macro_use]
mod i18n;
mod app_dirs;
mod agent_bridge;
mod agent_clients;
mod agent_setup;
mod cloud_mcp;
mod updater;
mod view_capture;
mod animation;
mod app_pages;
mod appearance;
mod assets;
mod bundle;
mod chrome;
mod decorations;
mod diagram_viewer;
mod editing;
mod exports;
mod find;
mod frontmatter;
mod fonts;
mod glass;
mod formula_job;
mod formula_texture;
mod graphics;
mod link_preview;
mod links;
mod media_copy;
mod memory;
mod momentum;
mod note_folders;
mod live;
mod math_break;
mod math_wrap;
mod python_cell;
mod python_env;
mod python_group;
mod quick_switcher;
mod seed;
mod seed_picker;
mod syntax;
mod live_projection;
mod mode_switcher;
mod motion;
mod note;
mod outline;
mod reader_layout;
mod slider;
mod spell;
mod source_chrome;
mod step_cards;
mod step_layout;
mod settings;
mod svg_theme;
mod choice;
mod context_menu;
mod repair_panel;
mod recent;
mod remote;
mod session;
mod split_sync;
mod shortcuts;
mod tab_placement;
mod table;
mod task_box;
mod wide;
mod tabs;
mod workspace;
mod workspace_search;
mod zoom;
mod zoom_surface;

use crate::i18n::{n_, tr};
use graphics::{Graphic, GraphicRange, GraphicsPreview};
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use smd_document::{BlockKind, MathSnippet, RunKind, BOLD, ITALIC, STRIKE};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Read,
    Live,
    Source,
    Split,
}

struct DocumentWindow {
    owner: Rc<RefCell<Weak<tabs::Window>>>,
    file: gio::File,
    workspace_location: Rc<RefCell<Option<workspace::Location>>>,
    link_request: Cell<u64>,
    etag: RefCell<Option<glib::GString>>,
    format: note::Format,
    saved: RefCell<String>,
    saving: Cell<bool>,
    /// The file's version (etag) that changed on disk under unsaved edits,
    /// until the writer reloads it or keeps theirs. Autosave waits
    /// meanwhile and the conflict banner stays up.
    conflict: RefCell<Option<glib::GString>>,
    conflict_bar: gtk::Revealer,
    /// Watches the file so a change by another program is seen at once,
    /// not only when the window is next focused.
    disk_monitor: RefCell<Option<gio::FileMonitor>>,
    disk_check: RefCell<Option<glib::SourceId>>,
    exporting: Cell<bool>,
    export_dialog_open: Cell<bool>,
    mode: Cell<Mode>,
    revision: Cell<u64>,
    rendered_revision: Cell<Option<u64>>,
    outline_revision: Cell<Option<u64>>,
    preview_refresh: RefCell<Option<glib::SourceId>>,
    split_text: RefCell<Option<Vec<smd_document::Block>>>,
    font_refresh: RefCell<Option<glib::SourceId>>,
    /// The reading position across a re-render.
    font_anchor: RefCell<Option<session::Anchor>>,
    /// A hidden view's content is released after a while; the reading
    /// position is kept for when it is shown again.
    release_timer: RefCell<Option<glib::SourceId>>,
    /// The place last read, once scrolling settled, in which view and at
    /// what scroll value (see `session::reading_place`).
    settled_anchor: RefCell<Option<(session::Anchor, gtk::TextView, f64)>>,
    released_anchor: RefCell<Option<session::Anchor>>,
    /// `<details>` sections (by order in the note) opened or closed by the
    /// reader, against their default.
    details_toggled: RefCell<std::collections::HashSet<usize>>,
    zoom: zoom::Zoom,
    editor: gtk::TextView,
    source: gtk::TextBuffer,
    live: Rc<live::LiveEditor>,
    projection: Rc<OnceCell<Rc<live_projection::Projection>>>,
    preview: gtk::TextView,
    graphics: RefCell<Option<Rc<GraphicsPreview>>>,
    body: gtk::Paned,
    source_viewport: zoom_surface::Surface,
    source_column: gtk::Box,
    source_chrome: Rc<source_chrome::SourceChrome>,
    spell: Rc<spell::Checker>,
    read_viewport: zoom_surface::Surface,
    read_pane: gtk::ScrolledWindow,
    toolbar: gtk::Box,
    study: gtk::Revealer,
    study_title: gtk::Label,
    outline: Rc<outline::Outline>,
    folders: gtk::ToggleButton,
    /// Not yet written anywhere: the first save asks where to keep it.
    untitled: Cell<bool>,
    /// A startup Untitled note that gives way to the next opened note.
    placeholder: Cell<bool>,
    /// Qt's autosave: an existing note is written 900 ms after its last edit.
    autosave: RefCell<Option<glib::SourceId>>,
    /// Where each rendered block starts: (reader offset, source offset),
    /// both in characters.
    /// Marks, not offsets: rendered formulas and pictures replace their
    /// source text in the reader afterwards.
    anchors: RefCell<Vec<(gtk::TextMark, i32)>>,
    split_scroll: split_sync::State,
}

type DocumentView = (
    Rc<DocumentWindow>,
    gtk::WindowHandle,
    gtk::Box,
    gio::SimpleActionGroup,
);

impl DocumentWindow {
    fn create(
        host: &Rc<tabs::Window>,
        file: &gio::File,
        location: Option<workspace::Location>,
    ) -> Result<DocumentView, String> {
        let reading_font = fonts::ReadingFont::get();
        let untitled = session::is_untitled(file);
        let (text, etag, format) = if untitled {
            (String::new(), None, note::Format::Markdown { utf8_bom: false })
        } else {
            note::Format::open(file)?
        };
        let editor = text_view(true);
        memory::report_frames(&editor);
        memory::watch_editing(&editor);
        let source = editor.buffer();
        source.set_enable_undo(false);
        source.set_text(&text);
        source.set_enable_undo(true);
        let live = live::LiveEditor::attach(source.clone(), &editor);
        let projection = Rc::new(OnceCell::<Rc<live_projection::Projection>>::new());
        let preview = text_view(false);
        wide::keys_pan_hovered(&preview);
        let zoom = zoom::Zoom::new();
        let source_pane = document_pane(&editor);
        let read_pane = document_pane(&preview);
        let source_viewport = zoom_surface::Surface::new(
            &chrome::cap_width(&editor, &source_pane),
            &source_pane,
            &editor,
        );
        let source_chrome = source_chrome::SourceChrome::attach(&editor, &source_pane);
        let spell = spell::Checker::attach(&editor);
        let source_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        source_viewport.set_vexpand(true);
        source_column.append(&source_viewport);
        source_column.append(&source_chrome.status);
        let read_viewport = zoom_surface::Surface::new(
            &chrome::cap_width(&preview, &read_pane),
            &read_pane,
            &preview,
        );
        let body = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&source_column)
            .end_child(&read_viewport)
            .resize_start_child(true)
            .resize_end_child(true)
            .wide_handle(true)
            .position(500)
            .build();
        let owner = Rc::new(RefCell::new(Rc::downgrade(host)));
        let note_actions = gio::SimpleActionGroup::new();
        let header = chrome::header("");
        let open = chrome::labeled_action("smd-file-symbolic", tr("Open note"));
        let save = chrome::action_button("smd-save-symbolic", tr("Save note"));
        let folders = gtk::ToggleButton::builder()
            .icon_name("smd-sidebar-symbolic")
            .tooltip_text(tr("Workspace folders"))
            .build();
        folders.update_property(&[gtk::accessible::Property::Label(tr("Workspace folders"))]);
        folders.add_css_class("header-action");
        crate::glass::install(&folders);
        let open_folder = chrome::action_button("smd-folder-symbolic", tr("Open folder"));
        header.start.append(&folders);
        let undo = chrome::action_button("smd-undo-symbolic", tr("Undo"));
        let redo = chrome::action_button("smd-redo-symbolic", tr("Redo"));
        for button in [&open_folder, &open, &save, &undo, &redo] {
            button.add_css_class("header-action");
            header.start.append(button);
        }
        for (button, redo) in [(&undo, false), (&redo, true)] {
            let source = source.clone();
            let projection = projection.clone();
            button.connect_clicked(move |_| {
                if let Some(editor) = projection.get() {
                    editor.history(redo);
                } else if redo {
                    source.redo();
                } else {
                    source.undo();
                }
            });
        }
        let find_button = chrome::action_button("smd-find-symbolic", tr("Find in note"));
        find_button.add_css_class("header-action");
        header.end.append(&find_button);
        // As the Qt toolbar: insert media, LaTeX repair, share and a menu of
        // less frequent note actions.
        let repair = chrome::action_button("smd-bug-symbolic", tr("Fix LaTeX"));
        let share = chrome::action_button("smd-share-symbolic", tr("Share note"));
        let more = chrome::action_button("smd-more-symbolic", tr("More note actions"));
        more.update_property(&[gtk::accessible::Property::HasPopup(true)]);
        repair.set_action_name(Some("note.latex-repair"));
        share.set_action_name(Some("note.share"));
        for button in [&repair, &share, &more] {
            button.add_css_class("header-action");
            header.end.append(button);
        }
        // Below 1060 px Qt drops the "Open note" and "Export" labels and
        // moves insert, LaTeX repair and share into this menu.
        let compact = Rc::new(Cell::new(false));
        let narrow = compact.clone();
        let menu_actions = note_actions.clone();
        let counted = source.downgrade();
        more.connect_clicked(move |button| {
            // Greyed out with nothing to reopen, as in Qt.
            let reopen_action = menu_actions.lookup_action("reopen-tab").and_downcast::<gio::SimpleAction>();
            if let Some(action) = &reopen_action {
                action.set_enabled(tabs::has_closed());
            }
            let (reopen, save_as, switcher) =
                (shortcuts::hint("reopen_tab"), shortcuts::hint("save_as"), shortcuts::hint("quick_switcher"));
            let mut items = vec![
                ("smd-image-symbolic", tr("Insert image or file…"), "", "note.insert-media"),
                ("smd-undo-symbolic", tr("Reopen closed tab"), reopen.as_str(), "note.reopen-tab"),
                ("smd-save-symbolic", tr("Save as"), save_as.as_str(), "note.save-as"),
                ("smd-file-symbolic", tr("Quick switcher"), switcher.as_str(), "note.quick-switcher"),
            ];
            if narrow.get() {
                items.extend([
                    ("smd-bug-symbolic", tr("Fix LaTeX"), "", "note.latex-repair"),
                    ("smd-share-symbolic", tr("Share note"), "", "note.share"),
                ]);
            }
            // Counts live here, not on the page: Read and fullscreen stay clean.
            let stats = counted.upgrade().map(|buffer| {
                let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
                let (words, characters, minutes) = note_counts(&text);
                gtk::Label::builder()
                    .label(trf!(
                        "{words} words · {characters} characters · {minutes} min read",
                        words = words,
                        characters = characters,
                        minutes = minutes
                    ))
                    .xalign(0.0)
                    .wrap(true)
                    .css_classes(["menu-stats"])
                    .build()
                    .upcast::<gtk::Widget>()
            });
            let menu = chrome::action_menu(button, &items, stats.as_ref());
            // The shortcut stays live; only the menu row is greyed.
            if let Some(action) = reopen_action {
                menu.connect_closed(move |_| action.set_enabled(true));
            }
        });
        let export = chrome::labeled_action("smd-export-symbolic", tr("Export"));
        export.add_css_class("suggested-action");
        header.end.append(&export);
        chrome::on_width(&header.handle, {
            let (open, export, repair, share) =
                (open.downgrade(), export.downgrade(), repair.downgrade(), share.downgrade());
            move |width| {
                let narrow = width < 1060;
                if compact.replace(narrow) == narrow && width != 0 {
                    return;
                }
                for button in [&open, &export].into_iter().filter_map(|button| button.upgrade()) {
                    chrome::show_label(&button, !narrow);
                }
                for button in [&repair, &share].into_iter().filter_map(|button| button.upgrade()) {
                    button.set_visible(!narrow);
                }
            }
        });
        let fullscreen = gtk::Button::builder()
            .icon_name("smd-fullscreen-symbolic")
            .tooltip_text(tr("Study fullscreen (F11)"))
            .action_name("win.study")
            .build();
        fullscreen.update_property(&[gtk::accessible::Property::Label(tr("Study fullscreen (F11)"))]);
        fullscreen.add_css_class("icon-button");
        crate::glass::install(&fullscreen);
        let appearance = chrome::action_button("smd-settings-symbolic", tr("Settings"));
        appearance.add_css_class("header-action");
        header.end.append(&appearance);
        let modes = mode_switcher::Switcher::new();
        let actions = gtk::CenterBox::new();
        actions.add_css_class("document-modes");
        actions.set_start_widget(Some(&modes.widget));
        // Qt RowLayout default spacing.
        let view_controls = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        zoom.controls(&view_controls);
        view_controls.append(&fullscreen);
        let center_lock = gtk::ToggleButton::new();
        center_lock.add_css_class("icon-button");
        center_lock.add_css_class("center-lock");
        let locked = fonts::ReadingFont::get().is_none_or(|font| font.center_lock());
        center_lock.set_active(locked);
        zoom_surface::set_center_lock(locked);
        let describe = |button: &gtk::ToggleButton| {
            let (icon, tip) = if button.is_active() {
                ("smd-lock-symbolic", tr("Centre locked · click to allow horizontal movement"))
            } else {
                ("smd-lock-open-symbolic", tr("Lock document to centre"))
            };
            button.set_icon_name(icon);
            crate::glass::tip(button, tip);
            // A stable name; the pressed state says whether it is locked.
            button.update_property(&[gtk::accessible::Property::Label(tr("Lock document to centre"))]);
        };
        describe(&center_lock);
        center_lock.connect_toggled(move |button| {
            describe(button);
            zoom_surface::set_center_lock(button.is_active());
            if let Some(font) = fonts::ReadingFont::get() {
                font.set_center_lock(button.is_active());
            }
            if let Some(window) = button.root() {
                zoom_surface::relayout_all(&window);
            }
        });
        view_controls.append(&center_lock);
        actions.set_end_widget(Some(&view_controls));
        let toolbar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        toolbar.append(&actions);
        let surface = gtk::Overlay::new();
        surface.set_child(Some(&body));
        let find_bar = find::bar(&note_actions, &find_button, &editor, &preview);
        surface.add_overlay(&find_bar);
        // Study fullscreen bar, as Qt's StudyControls: contents, the note's
        // name, save, export, exit and centre lock. Hidden while reading; it
        // slides in when the pointer reaches the top edge and leaves 2.2 s
        // after the pointer does. Event driven, no timer while idle.
        let study_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        study_bar.add_css_class("study-bar");
        let study_contents = chrome::action_button("smd-contents-symbolic", tr("Table of contents"));
        let study_title = gtk::Label::builder().hexpand(true).xalign(0.0).ellipsize(pango::EllipsizeMode::End).css_classes(["study-title"]).build();
        let study_save = chrome::action_button("smd-save-symbolic", tr("Save note"));
        study_save.set_action_name(Some("note.save"));
        let study_export = chrome::action_button("smd-export-symbolic", tr("Export note"));
        let study_exit = chrome::action_button("smd-fullscreen-exit-symbolic", tr("Exit fullscreen (Esc · F11)"));
        study_exit.set_action_name(Some("win.study"));
        let study_lock = gtk::ToggleButton::new();
        for button in [study_contents.upcast_ref::<gtk::Widget>(), study_save.upcast_ref(), study_export.upcast_ref(), study_exit.upcast_ref(), study_lock.upcast_ref()] {
            button.add_css_class("icon-button");
        }
        study_bar.append(&study_contents);
        study_bar.append(&study_title);
        for button in [study_save.upcast_ref::<gtk::Widget>(), study_export.upcast_ref(), study_exit.upcast_ref(), study_lock.upcast_ref()] {
            study_bar.append(button);
        }
        let study = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(220)
            .valign(gtk::Align::Start)
            .child(&study_bar)
            .visible(false)
            .build();
        surface.add_overlay(&study);
        study_reveal(&surface, &study, &study_bar);
        clear_of_study(&study, &find_bar);
        center_lock.bind_property("active", &study_lock, "active").bidirectional().sync_create().build();
        center_lock.bind_property("icon-name", &study_lock, "icon-name").sync_create().build();
        center_lock.bind_property("tooltip-text", &study_lock, "tooltip-text").sync_create().build();
        crate::glass::install(&study_lock);
        study_lock.update_property(&[gtk::accessible::Property::Label(tr("Lock document to centre"))]);
        let workspace = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let sidebar = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideRight)
            .hexpand(false)
            .visible(false)
            .build();
        let target_window = owner.clone();
        let search_window = target_window.clone();
        let workspace_location = Rc::new(RefCell::new(location));
        let folder_page = workspace::sidebar(
            &open_folder,
            &note_actions,
            workspace_location.clone(),
            move |file, location| {
                if let Some(host) = target_window.borrow().upgrade() {
                    host.add(&file, Some(location));
                }
            },
            move |location| {
                if let Some(host) = search_window.borrow().upgrade() {
                    let target = Rc::downgrade(&host);
                    workspace_search::present(
                        &host.root,
                        location,
                        host.search_snapshots(),
                        move |file, folder, span, text| {
                            if let Some(host) = target.upgrade() {
                                if host.add(&file, folder) {
                                    host.highlight_search_match(span, text);
                                }
                            }
                        },
                    );
                }
            },
        );
        let switcher = gio::SimpleAction::new("quick-switcher", None);
        let (switch_window, switch_location) = (owner.clone(), workspace_location.clone());
        switcher.connect_activate(move |_, _| {
            let Some(host) = switch_window.borrow().upgrade() else { return };
            let root = switch_location.borrow().as_ref().and_then(|location| location.root.path());
            let mut known = Vec::new();
            for tab in tabs::agent_tabs() {
                if tab.document.untitled.get() {
                    continue;
                }
                if let Some(path) = tab.document.file.path() {
                    let mut item = quick_switcher::Candidate::new(path, root.as_deref());
                    item.open = true;
                    item.active = tab.active;
                    known.push(item);
                }
            }
            for (rank, file) in recent::files().into_iter().enumerate() {
                if let Some(path) = file.path().filter(|path| path.is_file()) {
                    let mut item = quick_switcher::Candidate::new(path, root.as_deref());
                    item.recent = Some(rank);
                    known.push(item);
                }
            }
            let target = Rc::downgrade(&host);
            let location = switch_location.clone();
            quick_switcher::present(&host.root, root, known, palette_commands(), move |file| {
                if let Some(host) = target.upgrade() {
                    host.add(&file, workspace::location_for(&location.borrow(), &file));
                }
            });
        });
        note_actions.add_action(&switcher);
        let source_position = projection.clone();
        let outline = outline::Outline::new(&editor, &preview, move |offset| {
            source_position
                .get()
                .map_or(offset, |editor| editor.to_view(offset))
        });
        // The page scrollbar names the section while it is dragged.
        for viewport in [&source_viewport, &read_viewport] {
            let outline = Rc::downgrade(&outline);
            viewport.set_section_lookup(Rc::new(move |view, offset| {
                outline.upgrade().and_then(|outline| outline.section_at(view, offset))
            }));
        }
        let pages = gtk::Stack::new();
        pages.set_vexpand(true);
        pages.add_named(&folder_page, Some("folder"));
        pages.add_named(&outline.widget, Some("contents"));
        let file_section = gtk::ToggleButton::with_label(tr("Folder"));
        file_section.set_active(true);
        let contents = gtk::ToggleButton::with_label(tr("Contents"));
        contents.set_group(Some(&file_section));
        let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        switcher.add_css_class("mode-switcher");
        switcher.append(&file_section);
        switcher.append(&contents);
        let sidebar_panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
        sidebar_panel.add_css_class("workspace-drawer");
        sidebar_panel.append(
            &gtk::Label::builder()
                .label(tr("Your files"))
                .xalign(0.0)
                .css_classes(["workspace-title"])
                .build(),
        );
        sidebar_panel.append(&switcher);
        sidebar_panel.append(&pages);
        let (target, recent_location) = (owner.clone(), workspace_location.clone());
        sidebar_panel.append(&recent::panel(move |file| {
            if let Some(host) = target.borrow().upgrade() {
                host.add(&file, workspace::location_for(&recent_location.borrow(), &file));
            }
        }));
        let new_window = gtk::Button::with_label(tr("New window"));
        new_window.add_css_class("pill");
        new_window.add_css_class("new-window");
        new_window.set_action_name(Some("app.new-window"));
        crate::glass::tip(&new_window, tr("New window (Ctrl+N)"));
        sidebar_panel.append(&new_window);
        sidebar.set_child(Some(&sidebar_panel));
        let folder_stack = pages.clone();
        file_section.connect_toggled(move |button| {
            if button.is_active() {
                folder_stack.set_visible_child_name("folder");
            }
        });
        let folder_toggle = folders.clone();
        open_folder.connect_clicked(move |_| {
            file_section.set_active(true);
            folder_toggle.set_active(true);
        });
        let target = sidebar.downgrade();
        let target_window = owner.clone();
        folders.connect_toggled(move |button| {
            let open = button.is_active();
            if let Some(host) = target_window.borrow().upgrade() {
                if !host.window.is_fullscreen() {
                    host.sidebar_open.set(open);
                }
            }
            if let Some(sidebar) = target.upgrade() {
                if open {
                    sidebar.set_visible(true);
                }
                sidebar.set_reveal_child(open);
                if !open && !sidebar.is_child_revealed() {
                    sidebar.set_visible(false);
                }
            }
        });
        sidebar.connect_child_revealed_notify(|sidebar| {
            if !sidebar.reveals_child() && !sidebar.is_child_revealed() {
                sidebar.set_visible(false);
            }
        });
        surface.set_hexpand(true);
        surface.set_vexpand(true);
        workspace.append(&sidebar);
        workspace.append(&surface);
        let (conflict_bar, keep_mine, reload_disk) = conflict_banner();
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layout.append(&toolbar);
        layout.append(&conflict_bar);
        layout.append(&workspace);
        layout.set_vexpand(true);
        let document = Rc::new(Self {
            owner,
            file: file.clone(),
            workspace_location,
            link_request: Cell::new(0),
            etag: RefCell::new(etag),
            format,
            saved: RefCell::new(text),
            saving: Cell::new(false),
            conflict: RefCell::new(None),
            conflict_bar,
            disk_monitor: RefCell::new(None),
            disk_check: RefCell::new(None),
            exporting: Cell::new(false),
            export_dialog_open: Cell::new(false),
            mode: Cell::new(Mode::Read),
            revision: Cell::new(0),
            rendered_revision: Cell::new(None),
            outline_revision: Cell::new(None),
            preview_refresh: RefCell::new(None),
            split_text: RefCell::new(None),
            font_refresh: RefCell::new(None),
            release_timer: RefCell::new(None),
            settled_anchor: RefCell::new(None),
            released_anchor: RefCell::new(None),
            details_toggled: RefCell::new(std::collections::HashSet::new()),
            font_anchor: RefCell::new(None),
            zoom,
            editor,
            source,
            live,
            projection,
            preview,
            graphics: RefCell::new(None),
            body,
            source_viewport,
            source_column,
            source_chrome,
            spell,
            read_viewport,
            read_pane,
            toolbar,
            folders,
            study,
            study_title,
            outline,
            untitled: Cell::new(untitled),
            placeholder: Cell::new(false),
            autosave: RefCell::new(None),
            anchors: RefCell::new(Vec::new()),
            split_scroll: Default::default(),
        });
        session::track_position(&document);
        let target = Rc::downgrade(&document);
        contents.connect_toggled(move |button| {
            if button.is_active() {
                if let Some(document) = target.upgrade() {
                    document.refresh_source_outline();
                }
                pages.set_visible_child_name("contents");
            }
        });
        if let Some(settings) = reading_font.as_ref() {
            settings.watch(&document);
            document.update_reading_appearance(settings, false);
        }
        document.zoom.bind(&document, &note_actions);
        appearance.set_sensitive(reading_font.is_some());
        let target = Rc::downgrade(&document);
        appearance.connect_clicked(move |_| {
            if let (Some(document), Some(settings)) = (target.upgrade(), reading_font.as_ref()) {
                let Some(host) = document.host() else { return };
                let weak = Rc::downgrade(&document);
                settings.present(&host.root, move |text| {
                    if let Some(document) = weak.upgrade() {
                        document.notify(text);
                    }
                });
            }
        });
        let mut group: Option<gtk::ToggleButton> = None;
        let split_button: RefCell<Option<gtk::ToggleButton>> = RefCell::new(None);
        let read_button: RefCell<Option<gtk::ToggleButton>> = RefCell::new(None);
        // An empty note (Untitled or just made in the folder list) opens
        // ready for typing.
        let initial_mode = if document.source.char_count() == 0 {
            Mode::Live
        } else {
            session::last_mode()
        };
        for (mode, label, action_name) in [
            (Mode::Live, n_("Live"), "mode-live"),
            (Mode::Source, n_("Source"), "mode-source"),
            (Mode::Read, n_("Read"), "mode-read"),
            (Mode::Split, n_("Split"), "mode-split"),
        ] {
            let button = gtk::ToggleButton::with_label(tr(label));
            if mode == Mode::Split {
                split_button.replace(Some(button.clone()));
            }
            if mode == Mode::Read {
                read_button.replace(Some(button.clone()));
            }
            button.set_group(group.as_ref());
            if group.is_none() {
                group = Some(button.clone());
            }
            button.set_active(mode == initial_mode);
            let weak = Rc::downgrade(&document);
            button.connect_toggled(move |button| {
                if button.is_active() {
                    if let Some(document) = weak.upgrade() {
                        session::carry_position(&document, || document.change_mode(mode));
                        // New notes open in the last chosen mode, as Qt's
                        // shared `readingMode`.
                        let name = document.mode_name();
                        fonts::update_settings(|file| file.set_string("Session", "Mode", name));
                    }
                }
            });
            modes.append(&button);
            let action = gio::SimpleAction::new(action_name, None);
            let target = button.downgrade();
            action.connect_activate(move |_, _| {
                // A hidden Split (narrow window) is unavailable, as in Qt.
                if let Some(button) = target.upgrade().filter(|button| button.is_visible()) {
                    button.set_active(true);
                }
            });
            note_actions.add_action(&action);
        }
        document.change_mode(initial_mode);
        // Qt offers Split and the zoom slider only from 1000 px wide; a
        // narrower window leaves Split for Read.
        if let (Some(split), Some(read)) = (split_button.take(), read_button.take()) {
            let slider = document.toolbar.first_child().and_then(|row| zoom_slider(&row));
            let read = read.downgrade();
            chrome::on_width(&document.toolbar, move |width| {
                let wide = width >= 1000;
                split.set_visible(wide);
                if let Some(slider) = &slider {
                    slider.set_visible(wide);
                }
                if !wide && split.is_active() {
                    if let Some(read) = read.upgrade() {
                        read.set_active(true);
                    }
                }
            });
        }
        let weak = Rc::downgrade(&document);
        document.preview.connect_map(move |_| {
            if let Some(document) = weak.upgrade() {
                if document.rendered_revision.get() != Some(document.revision.get()) {
                    document.render();
                } else {
                    document.load_visible_graphics();
                }
            }
        });
        for view in [&document.preview, &document.editor] {
            let weak = Rc::downgrade(&document);
            view.connect_unmap(move |_| {
                if let Some(document) = weak.upgrade() {
                    document.schedule_release();
                }
            });
        }
        let weak = Rc::downgrade(&document);
        document.preview.connect_left_margin_notify(move |view| {
            if let Some(document) = weak.upgrade() {
                // Margins follow the window's width: text reflows under the
                // unmoved scrollbar, so put the reading place back.
                session::keep_place_on_resize(&document, view);
            }
        });
        // Pictures fit the reading column: measured from the column itself
        // (the view's own width still lags while the Split pane or the
        // window resizes, which left diagrams cropped on both sides).
        if let Some(reader) = document.preview.downcast_ref::<decorations::ReaderView>() {
            let weak = Rc::downgrade(&document);
            reader.connect_column_changed(move |width| {
                if let Some(document) = weak.upgrade() {
                    if let Some(graphics) = document.graphics.borrow().as_ref() {
                        graphics.resize_pictures(width);
                    }
                }
            });
        }
        let weak = Rc::downgrade(&document);
        document
            .read_pane
            .vadjustment()
            .connect_value_changed(move |_| {
                if let Some(document) = weak.upgrade() {
                    document.load_visible_graphics();
                }
            });
        let weak = Rc::downgrade(&document);
        document.read_pane.vadjustment().connect_changed(move |_| {
            if let Some(document) = weak.upgrade() {
                document.load_visible_graphics();
            }
        });
        let diagram_click = gtk::GestureClick::new();
        diagram_click.set_button(gdk::BUTTON_PRIMARY);
        diagram_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&document);
        // A press on a copy button is the button's (its grab hides it from
        // a pick at release).
        let on_copy = Rc::new(Cell::new(false));
        let pressed = on_copy.clone();
        let target = weak.clone();
        diagram_click.connect_pressed(move |_, _, x, y| {
            pressed.set(target.upgrade().is_some_and(|document| media_copy::on_button(&document.preview, x, y)));
        });
        // One click opens the viewer, as in the Qt reader; a drag that
        // selects text cancels the click before it is released.
        diagram_click.connect_released(move |gesture, presses, x, y| {
            if presses == 1 && !on_copy.take() {
                if let Some(document) = weak.upgrade() {
                    let Some(host) = document.host() else { return };
                    if let Some(graphics) = document.graphics.borrow().as_ref() {
                        let editor = weak.clone();
                        let edit = move |target: &str, occurrence: usize, action: &'static str| {
                            if let Some(document) = editor.upgrade() {
                                document.edit_image(target, occurrence, action);
                            }
                        };
                        if graphics.open_diagram(&host.root, x, y, edit) {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                            return;
                        }
                    }
                    // A step card's buttons and pictures take it from here.
                    if step_cards::open_click(&document.preview, x, y) {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            }
        });
        document.preview.add_controller(diagram_click);
        links::connect_reader(&document.preview);
        step_cards::hover_keys(&document.preview);
        let follow_link = gio::SimpleAction::new("follow-link", Some(glib::VariantTy::STRING));
        let target = Rc::downgrade(&document);
        follow_link.connect_activate(move |_, parameter| {
            if let (Some(document), Some(href)) =
                (target.upgrade(), parameter.and_then(glib::Variant::str))
            {
                document.follow_link(href);
            }
        });
        note_actions.add_action(&follow_link);
        let notify = gio::SimpleAction::new("notify", Some(glib::VariantTy::STRING));
        let target = Rc::downgrade(&document);
        notify.connect_activate(move |_, parameter| {
            if let (Some(document), Some(text)) = (target.upgrade(), parameter.and_then(glib::Variant::str)) {
                document.notify(text);
            }
        });
        note_actions.add_action(&notify);
        editing::attach(&document);
        split_sync::attach(&document);
        link_preview::attach(&document);
        let probe = media_probe(&document);
        context_menu::attach(&document.editor, Some(probe.clone()), Some(block_probe(&document)));
        context_menu::attach(&document.preview, Some(probe.clone()), None);
        media_copy::attach_hover(&document.editor, probe.clone());
        media_copy::attach_hover(&document.preview, probe);
        let copied = gio::SimpleAction::new("copied", Some(glib::VariantTy::STRING));
        let target = Rc::downgrade(&document);
        copied.connect_activate(move |_, parameter| {
            if let (Some(document), Some(text)) = (target.upgrade(), parameter.and_then(glib::Variant::str)) {
                if let Some(host) = document.host() {
                    chrome::brief_toast(&host.root, text);
                }
            }
        });
        note_actions.add_action(&copied);
        let diagram_click = gtk::GestureClick::new();
        diagram_click.set_button(gdk::BUTTON_PRIMARY);
        diagram_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&document);
        diagram_click.connect_pressed(move |gesture, presses, x, y| {
            if let Some(document) = weak.upgrade().filter(|document| !media_copy::on_button(&document.editor, x, y)) {
                if let Some(projection) = document.projection.get() {
                    let control = gesture.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
                    if presses == 1 && document.mode.get() == Mode::Live {
                        // Ctrl+click follows a link; a click on a linked
                        // picture (a YouTube card) follows it too.
                        if let Some(iter) = links::iter_at(&document.editor, x, y)
                            .filter(|iter| control || iter.paintable().is_some())
                        {
                            let offset = projection.to_source(iter.offset());
                            if let Some(href) = smd_document::link_at(&document.text(), offset) {
                                links::activate(&document.editor, &href);
                                gesture.set_state(gtk::EventSequenceState::Claimed);
                                return;
                            }
                        }
                    }
                    if document
                        .host()
                        .is_some_and(|host| projection.click_media(&host.root, presses, x, y))
                    {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    } else if presses == 1 {
                        step_cards::open_click(&document.editor, x, y);
                    }
                }
            }
        });
        document.editor.add_controller(diagram_click);
        let weak = Rc::downgrade(&document);
        document.source.connect_mark_set(move |_, _, mark| {
            if mark.name().as_deref() == Some("insert") {
                if let Some(document) = weak.upgrade() {
                    document.update_active_block();
                }
            }
        });
        let weak = Rc::downgrade(&document);
        document.source.connect_changed(move |_| {
            if let Some(document) = weak.upgrade() {
                document
                    .revision
                    .set(document.revision.get().wrapping_add(1));
                document.refresh_later();
                if document.is_dirty() {
                    document.placeholder.set(false);
                    document.autosave_later();
                } else if document.conflicted() {
                    // Edits undone back to the saved text: nothing is left
                    // to lose, so the other version simply loads.
                    document.check_disk_later();
                }
                // Unsaved text is kept for the next start, as Qt's drafts.
                session::schedule();
            }
        });
        let weak = Rc::downgrade(&document);
        keep_mine.connect_clicked(move |_| {
            if let Some(document) = weak.upgrade() {
                document.keep_mine();
            }
        });
        let weak = Rc::downgrade(&document);
        reload_disk.connect_clicked(move |_| {
            if let Some(document) = weak.upgrade() {
                document.reload_from_disk();
            }
        });
        document.watch_disk();
        let weak = Rc::downgrade(&document);
        save.connect_clicked(move |_| {
            if let Some(document) = weak.upgrade() {
                document.save();
            }
        });
        let weak = Rc::downgrade(&document);
        export.connect_clicked(move |_| {
            if let Some(document) = weak.upgrade() {
                document.choose_export();
            }
        });
        let weak = Rc::downgrade(&document);
        study_export.connect_clicked(move |_| {
            if let Some(document) = weak.upgrade() {
                document.choose_export();
            }
        });
        let (sidebar_toggle, contents_page) = (document.folders.downgrade(), contents.downgrade());
        study_contents.connect_clicked(move |_| {
            if let (Some(toggle), Some(page)) = (sidebar_toggle.upgrade(), contents_page.upgrade()) {
                page.set_active(true);
                toggle.set_active(!toggle.is_active());
            }
        });
        let target = Rc::downgrade(&document);
        open.connect_clicked(move |_| {
            if let Some(host) = target.upgrade().and_then(|document| document.host()) {
                host.choose_note();
            }
        });
        let save_action = gio::SimpleAction::new("save", None);
        let weak = Rc::downgrade(&document);
        save_action.connect_activate(move |_, _| {
            if let Some(document) = weak.upgrade() {
                document.save();
            }
        });
        note_actions.add_action(&save_action);
        let actions: [(&str, fn(&Rc<DocumentWindow>)); 9] = [
            ("insert-media", DocumentWindow::insert_media),
            ("export-pdf", DocumentWindow::choose_export),
            ("toggle-theme", |document| appearance::Skin::toggle_dark(&|text: &str| document.notify(text))),
            ("paste-plain", |document| editing::paste(document, true)),
            ("latex-repair", DocumentWindow::review_latex),
            ("share", DocumentWindow::share),
            ("save-as", DocumentWindow::save_as),
            ("new-note", |document| {
                if let Some(host) = document.host() {
                    host.new_untitled(false);
                }
            }),
            ("reopen-tab", |document| {
                if let Some(host) = document.host() {
                    if !host.reopen_closed() {
                        document.notify(tr("No recently closed notes."));
                    }
                }
            }),
        ];
        for (name, run) in actions {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(&document);
            action.connect_activate(move |_, _| {
                if let Some(document) = weak.upgrade() {
                    run(&document);
                }
            });
            note_actions.add_action(&action);
        }
        for (name, button) in [("open", &open), ("settings", &appearance), ("undo", &undo), ("redo", &redo)] {
            let action = gio::SimpleAction::new(name, None);
            let target = button.downgrade();
            action.connect_activate(move |_, _| {
                if let Some(button) = target.upgrade().filter(|button| button.is_sensitive()) {
                    button.emit_clicked();
                }
            });
            note_actions.add_action(&action);
        }
        Ok((document, header.handle, layout, note_actions))
    }

    fn set_study(&self, fullscreen: bool, sidebar_open: bool) {
        self.toolbar.set_visible(!fullscreen);
        self.study.set_visible(fullscreen);
        self.study.set_reveal_child(false);
        self.study_title.set_text(&self.file.parse_name().rsplit('/').next().unwrap_or_default().to_string());
        self.folders.set_active(!fullscreen && sidebar_open);
    }

    fn update_reading_appearance(self: &Rc<Self>, font: &fonts::ReadingFont, resize_math: bool) {
        let rerender = resize_math && self.preview.is_mapped();
        if rerender && self.font_anchor.borrow().is_none() && self.preview.visible_rect().y() > 0 {
            // The prose at the top and how far into its line the viewport
            // starts: text, unlike line numbers or offsets, survives tables
            // and maths being mounted in place of their source.
            self.font_anchor.replace(session::reading_place(self, &self.preview));
        }
        if resize_math {
            if let Some(editor) = self.projection.get() {
                editor.appearance(font.size());
            }
        }
        chrome::set_reading_margins(&self.preview, self.preview.width(), font.width());
        self.apply_editor_spacing(font);
        // Read spacing comes from line-height and block tags (`reader_layout`).
        self.preview.set_pixels_inside_wrap(0);
        self.preview.set_pixels_above_lines(0);
        self.preview.set_pixels_below_lines(0);
        if resize_math {
            self.rendered_revision.set(None);
        }
        if rerender {
            if let Some(timer) = self.font_refresh.take() {
                timer.remove();
            }
            let weak = Rc::downgrade(self);
            self.font_refresh.replace(Some(glib::timeout_add_local_once(
                Duration::from_millis(110),
                move || {
                    if let Some(document) = weak.upgrade() {
                        document.font_refresh.take();
                        let anchor = document.font_anchor.take();
                        if document.preview.is_mapped()
                            && document.rendered_revision.get() != Some(document.revision.get())
                        {
                            document.render();
                            if let Some(anchor) = anchor {
                                anchor.restore(&document.preview, true);
                            }
                        }
                    }
                },
            )));
        }
    }

    /// Live uses the reading font and line height; Source is the Qt code
    /// editor: monospace at 0.8× the reading size with a 1.7 leading,
    /// full-width with a gutter.
    fn apply_editor_spacing(&self, font: &fonts::ReadingFont) {
        let source = self.editor.has_css_class("source-code");
        let extra = if source {
            // Pango's natural mono line is ≈1.3 em; CodeMirror's leading 1.7.
            (font.size() * fonts::SOURCE_SCALE * 0.3).round() as i32
        } else {
            (font.size() * (font.line_height() - 1.0) - 4.0).max(0.0).round() as i32
        };
        if source {
            self.editor.set_left_margin(24);
            self.editor.set_right_margin(24);
            self.editor.set_top_margin(24);
        } else {
            self.editor.set_top_margin(26);
            chrome::set_reading_margins(&self.editor, self.editor.width(), font.width());
        }
        self.editor.set_pixels_inside_wrap(if source { extra / 2 } else { extra });
        // All of a line's spacing goes above it: GTK aborts on a pointer
        // in the space below a line that hides text (`live::sync_after`).
        self.editor.set_pixels_above_lines(extra);
        self.editor.set_pixels_below_lines(0);
    }

    fn text(&self) -> glib::GString {
        let buffer = &self.source;
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), true)
    }

    fn mode_name(&self) -> &'static str {
        match self.mode.get() {
            Mode::Read => "read",
            Mode::Live => "live",
            Mode::Source => "source",
            Mode::Split => "split",
        }
    }

    fn is_dirty(&self) -> bool {
        self.text().as_str() != self.saved.borrow().as_str()
    }

    /// What the reader is looking at, for agents (`get_context`): the
    /// visible source range with its line numbers and heading path, and
    /// the selection, in source code points.
    pub(crate) fn reading_context(&self, limit: usize) -> serde_json::Value {
        let text = self.text().to_string();
        let reading = matches!(self.mode.get(), Mode::Read | Mode::Split);
        let view = if reading { &self.preview } else { &self.editor };
        let direct = !reading && view.buffer() == self.source;
        let anchors = if reading { self.anchors() } else { Vec::new() };
        let length = text.chars().count() as i32;
        // A view offset to the source: exact in the editor, the start of
        // its rendered block in the reader.
        let block_start = |offset: i32| -> i32 {
            if direct {
                return offset.min(length);
            }
            let after = anchors.partition_point(|anchor| anchor.0 <= offset);
            after.checked_sub(1).map_or(0, |index| anchors[index].1)
        };
        let block_end = |offset: i32| -> i32 {
            if direct {
                return offset.min(length);
            }
            let after = anchors.partition_point(|anchor| anchor.0 <= offset);
            anchors.get(after).map_or(length, |anchor| anchor.1)
        };
        let (mut start, mut end) = (0, length);
        if view.is_mapped() && (direct || !anchors.is_empty()) {
            let rect = view.visible_rect();
            let (top, _) = view.line_at_y(rect.y().max(0));
            let (mut bottom, _) = view.line_at_y(rect.y() + rect.height());
            if !bottom.ends_line() {
                bottom.forward_to_line_end();
            }
            start = block_start(top.offset());
            end = block_end(bottom.offset()).max(start);
        }
        let chars: Vec<char> = text.chars().collect();
        let line_of = |offset: i32| 1 + chars[..offset.clamp(0, length) as usize].iter().filter(|c| **c == '\n').count();
        let shown = ((end - start) as usize).min(limit);
        let visible: String = chars[start as usize..start as usize + shown].iter().collect();
        let returned_end = start + shown as i32;
        // The headings above the top of the view, outermost first.
        let mut path: Vec<(usize, String)> = Vec::new();
        let mut fence: Option<String> = None;
        for line in chars[..start as usize].iter().collect::<String>().lines() {
            let trimmed = line.trim_start();
            if let Some(open) = &fence {
                if trimmed.starts_with(open.as_str()) {
                    fence = None;
                }
                continue;
            }
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                fence = Some(trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect());
                continue;
            }
            let level = trimmed.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&level) && trimmed[level..].starts_with(' ') {
                path.retain(|(depth, _)| *depth < level);
                path.push((level, trimmed[level..].trim().trim_end_matches('#').trim().to_owned()));
            }
        }
        let heading_path: Vec<String> = path.into_iter().map(|(_, title)| title).collect();
        let mut value = serde_json::json!({
            "reading": {
                "offset": start,
                "heading": heading_path.last().cloned().unwrap_or_default(),
                "headingPath": heading_path,
                "visibleText": visible.trim().chars().take(2000).collect::<String>(),
            },
            "visibleSource": {
                "start": start,
                "end": returned_end,
                "text": visible,
                "firstLine": line_of(start),
                "lastLine": line_of((end - 1).max(start)),
                "returned_chars": shown,
            },
        });
        let buffer = view.buffer();
        if let Some((from, to)) = buffer.selection_bounds() {
            let selected = buffer.text(&from, &to, false).to_string();
            let (first, last) = (block_start(from.offset()), block_end(to.offset()));
            value["selection"] = serde_json::json!({
                "text": selected.chars().take(20_000).collect::<String>(),
                "start": first,
                "end": last.max(first),
                // In the reader the range is the blocks holding it.
                "exact": direct,
                "firstLine": line_of(first),
                "lastLine": line_of((last - 1).max(first)),
            });
        }
        value
    }

    /// A still of the reader's current frame laid over it (see `render`).
    fn cover_reader(&self) -> Option<gtk::Picture> {
        let overlay = self.read_pane.parent().and_downcast::<gtk::Overlay>()?;
        // Typing faster than the page settles keeps the first still (the
        // page under it may be mid-layout), handed to the newest render.
        let mut child = overlay.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.has_css_class("reader-still") {
                let cover = widget.downcast::<gtk::Picture>().ok()?;
                cover.set_widget_name(&format!("{}", cover.widget_name().parse::<u32>().unwrap_or(0) + 1));
                return Some(cover);
            }
        }
        let (width, height) = (self.preview.width(), self.preview.height());
        if width <= 0 || height <= 0 {
            return None;
        }
        let still = gtk::WidgetPaintable::new(Some(&self.preview)).current_image();
        let cover = gtk::Picture::builder()
            .paintable(&still)
            .can_shrink(false)
            .content_fit(gtk::ContentFit::Fill)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .can_target(false)
            .css_classes(["reader-still"])
            .build();
        cover.set_size_request(width, height);
        overlay.add_overlay(&cover);
        // The page under the still is hidden, not painted over: the still
        // then sits on the window's own (possibly translucent) paper.
        self.read_pane.set_opacity(0.0);
        Some(cover)
    }

    /// Lift the still once the rebuilt page holds its place (the kept
    /// block's position is unchanged for a few frames), at most ~0.5 s.
    fn uncover_when_settled(&self, cover: gtk::Picture) {
        let view = self.preview.clone();
        let pane = self.read_pane.clone();
        let started = std::time::Instant::now();
        let generation = cover.widget_name();
        let steady = std::cell::Cell::new(0);
        let last = std::cell::Cell::new(i32::MIN);
        view.add_tick_callback(move |view, _| {
            if cover.widget_name() != generation {
                // A newer render owns the still now.
                return glib::ControlFlow::Break;
            }
            let y = view.vadjustment().map_or(0, |scroll| scroll.value() as i32);
            let upper = view.vadjustment().map_or(0, |scroll| scroll.upper() as i32);
            let key = y.wrapping_mul(31).wrapping_add(upper);
            steady.set(if last.replace(key) == key { steady.get() + 1 } else { 0 });
            if steady.get() >= 3 || started.elapsed() > std::time::Duration::from_millis(500) {
                if let Some(overlay) = cover.parent().and_downcast::<gtk::Overlay>() {
                    overlay.remove_overlay(&cover);
                }
                pane.set_opacity(1.0);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// Split: the reader range of the block holding the source caret.
    fn caret_block(&self) -> Option<(i32, i32)> {
        let caret = self.source.iter_at_mark(&self.source.get_insert()).offset();
        let anchors = self.anchors();
        // Anchors are (reader offset, source offset), in document order.
        let after = anchors.partition_point(|anchor| anchor.1 <= caret);
        let start = anchors.get(after.checked_sub(1)?)?.0;
        let end = anchors.get(after).map_or_else(|| self.preview.buffer().end_iter().offset(), |next| next.0);
        (end > start).then_some((start, end))
    }

    /// Mark the edited block in Split's reader (cleared in other modes).
    fn update_active_block(&self) {
        if let Some(reader) = self.preview.downcast_ref::<decorations::ReaderView>() {
            reader.set_active_block(if self.mode.get() == Mode::Split { self.caret_block() } else { None });
        }
    }

    fn change_mode(&self, mode: Mode) {
        memory::mode_switch(&format!("{:?}", mode));
        self.mode.set(mode);
        if mode != Mode::Split {
            self.split_text.take();
        }
        self.update_active_block();
        let displays_read = matches!(mode, Mode::Read | Mode::Split);
        let displays_source = mode != Mode::Read;
        self.body
            .set_start_child(displays_source.then_some(&self.source_column));
        self.body
            .set_end_child(displays_read.then_some(&self.read_viewport));
        if mode == Mode::Split {
            // Margins sized for the whole window would make the reader's
            // minimum wider than its half, pushing its text off screen.
            // Tables and cards are sized to the reading column too, so
            // lay the reader out for its half before it is allocated.
            // Source and reader share the width evenly, both wholly on
            // screen; the divider then moves where it is dragged.
            let (body, preview) = (self.body.downgrade(), self.preview.downgrade());
            self.body.add_tick_callback(move |_, _| {
                let Some(body) = body.upgrade() else { return glib::ControlFlow::Break };
                if body.width() <= 0 {
                    return glib::ControlFlow::Continue;
                }
                if let Some(preview) = preview.upgrade() {
                    let percent = fonts::ReadingFont::get().map_or(90.0, |font| font.width());
                    chrome::set_reading_margins(&preview, (body.width() / 2 - 8).max(1), percent);
                }
                body.set_position(body.width() / 2);
glib::ControlFlow::Break
            });
        }
        let live = mode == Mode::Live;
        self.editor.set_monospace(!live);
        if live {
            self.editor.add_css_class("document-live");
            let projection = self.projection.get_or_init(|| {
                let projection = live_projection::Projection::new(
                    &self.editor,
                    &self.source,
                    self.file.clone(),
                    self.format.clone(),
                );
                self.editor
                    .downcast_ref::<decorations::ReaderView>()
                    .unwrap()
                    .attach_projection(&projection);
                projection
            });
            projection.toggle(true, self.reading_size());
        } else {
            self.editor.remove_css_class("document-live");
            if let Some(projection) = self.projection.get() {
                projection.toggle(false, self.reading_size());
            }
        }
        self.live.set_mode(displays_source && !live, false);
        self.live.colour();
        self.source_chrome.set_enabled(displays_source && !live);
        self.spell.set_active(displays_source);
        if let Some(font) = fonts::ReadingFont::get() {
            self.apply_editor_spacing(&font);
        }
        if displays_read {
            if self.rendered_revision.get() != Some(self.revision.get()) {
                self.render();
            } else {
                self.load_visible_graphics();
            }
        } else {
            self.refresh_source_outline();
        }
        self.focus_view();
    }

    /// Keyboard focus on the note itself, so arrows, Page Up/Down and Home
    /// scroll or move at once, without a click first.
    pub(crate) fn focus_view(&self) {
        if self.mode.get() == Mode::Read { self.preview.grab_focus(); } else { self.editor.grab_focus(); }
    }

    fn refresh_later(self: &Rc<Self>) {
        if self.mode.get() != Mode::Split {
            return;
        }
        if let Some(timer) = self.preview_refresh.take() {
            timer.remove();
        }
        let weak = Rc::downgrade(self);
        *self.preview_refresh.borrow_mut() = Some(glib::timeout_add_local_once(
            Duration::from_millis(120),
            move || {
                if let Some(document) = weak.upgrade() {
                    document.preview_refresh.take();
                    let revision = document.revision.get();
                    if !document.needs_split_render(revision) {
                        return;
                    }
                    let text = document.text().to_string();
                    let weak = Rc::downgrade(&document);
                    glib::spawn_future_local(async move {
                        let result = gio::spawn_blocking(move || {
                            let blocks = smd_document::rich_presentation_html(&text);
                            (text, blocks)
                        }).await;
                        let Some(document) = weak.upgrade().filter(|d| d.needs_split_render(revision)) else { return };
                        if let Ok((text, blocks)) = result {
                            document.render_split_edit(&text, blocks);
                        }
                    });
                }
            },
        ));
    }

    // An edit, tab mode change or explicit render may have overtaken a
    // queued parse. Never install an old set of anchors over a newer note.
    fn needs_split_render(&self, revision: u64) -> bool {
        self.mode.get() == Mode::Split && self.revision.get() == revision
            && self.rendered_revision.get() != Some(revision)
    }

    fn render(&self) {
        let text = self.text();
        let blocks = smd_document::rich_presentation_html(&text);
        self.render_blocks(&text, blocks);
    }

    fn render_split_edit(&self, text: &str, blocks: Vec<smd_document::Block>) {
        if let Some(mut previous) = self.split_text.take() {
            if self.patch_paragraph(text, &mut previous, &blocks) {
                self.split_text.replace(Some(blocks));
                self.rendered_revision.set(Some(self.revision.get()));
                self.outline_revision.set(Some(self.revision.get()));
                self.update_active_block();
                split_sync::align(self);
                return;
            }
        }
        self.render_blocks(text, blocks);
    }

    // A text-only paragraph keeps its line spacing and surrounding marks.
    // Rebuild for structural edits, changed heading offsets or styled text.
    fn patch_paragraph(&self, text: &str, previous: &mut [smd_document::Block], blocks: &[smd_document::Block]) -> bool {
        let buffer = self.preview.buffer();
        if previous.len() != blocks.len() || buffer.mark("find-active-start").is_some()
            || frontmatter::parse(text).is_some() || self.anchors.borrow().len() != blocks.len() {
            return false;
        }
        let mut changed = None;
        let mut offsets = Vec::with_capacity(blocks.len());
        for (index, (old, new)) in previous.iter_mut().zip(blocks).enumerate() {
            let Some(byte) = new.source_start else { return false };
            offsets.push((0, byte));
            old.source_start = Some(byte);
            if old == new { continue; }
            if changed.is_some() || old.kind != BlockKind::Paragraph || old.runs.len() != 1 || new.runs.len() != 1 {
                return false;
            }
            let run = &mut old.runs[0];
            let replacement = &new.runs[0].text;
            if run.marks != 0 || run.target.is_some() || !run.anchors.is_empty()
                || run.text.contains(['\n', '–', '—']) || replacement.contains(['\n', '–', '—'])
                || run.text.chars().next() != replacement.chars().next() || replacement.is_empty() {
                return false;
            }
            let original = std::mem::replace(&mut run.text, replacement.clone());
            if old != new { return false; }
            changed = Some((index, original, replacement));
        }
        let Some((index, original, replacement)) = changed else { return false };
        let offsets = char_anchors(text, offsets);
        if offsets.len() != blocks.len() { return false; }
        let start = buffer.iter_at_mark(&self.anchors.borrow()[index].0);
        let mut end = start;
        end.forward_to_line_end();
        if buffer.text(&start, &end, true).as_str() != original { return false; }
        // Keep the first character and newline so insertion inherits exactly
        // the paragraph's tags, including its collapsed top/bottom margins.
        let mut at = start;
        at.forward_char();
        buffer.delete(&mut at, &mut end);
        buffer.insert(&mut at, &replacement[replacement.chars().next().unwrap().len_utf8()..]);
        for ((_, source), (_, updated)) in self.anchors.borrow_mut().iter_mut().zip(offsets) {
            *source = updated;
        }
        true
    }

    fn render_blocks(&self, text: &str, blocks: Vec<smd_document::Block>) {
        let started = std::time::Instant::now();
        let released = self.released_anchor.take();
        let previous_graphics = self.graphics.borrow().clone();
        // Split keeps the edited block where it was on screen through the
        // re-render (and while its pictures and formulas load), instead of
        // the page jumping as it rebuilds.
        let edited = (self.mode.get() == Mode::Split && self.preview.is_mapped() && self.preview.width() > 0
            && self.rendered_revision.get().is_some())
            .then(|| self.caret_block())
            .flatten()
            .map(|(start, _)| {
                let line = self.preview.iter_location(&self.preview.buffer().iter_at_offset(start));
                self.preview.visible_rect().y() - line.y()
            });
        // Read rebuilt under the reader (an agent's edit, a change saved
        // elsewhere) stays on the passage being read, not the top.
        let kept = (self.mode.get() != Mode::Split
            && released.is_none()
            && self.rendered_revision.get().is_some()
            && self.preview.is_mapped()
            && self.preview.visible_rect().y() > 24)
            .then(|| session::reading_anchor(&self.preview))
            .flatten();
        self.graphics.take();
        let size = self.reading_size();
        let properties = frontmatter::parse(text);
        let toggled = self.details_toggled.borrow().clone();
        let (buffer, mut graphics, decorations, headings, code, anchors) =
            // Margins always collapse: the Qt reader's windowing of long notes
            // (over 80,000 characters) doubles every gap, which reads as
            // empty bands around headings; one rhythm for every note.
            preview_buffer_with(&blocks, size, properties.is_some(), false, &toggled);
        // Copying a table gives its Markdown as written in the note.
        for graphic in &mut graphics {
            if let Graphic::Table(model) = &mut graphic.content {
                model.find_source(text);
            }
        }
        let simple = self.mode.get() == Mode::Split && properties.is_none() && graphics.is_empty()
            && blocks.iter().all(|b| {
                matches!(b.kind, BlockKind::Paragraph | BlockKind::Heading)
                    && b.quote_depth == 0 && b.list_depth == 0 && b.details.is_none()
                    && b.callout_start.is_none() && b.source_start.is_some()
                    && b.runs.iter().all(|r| r.kind == RunKind::Text)
            });
        self.split_text.replace(simple.then_some(blocks));
        let reader = self.preview.downcast_ref::<decorations::ReaderView>().unwrap();
        // The page just rebuilt lays out (and typesets) over a few frames;
        // Split shows the last frame of the old page until the edited
        // block is back in place, so typing never flashes or jumps.
        let cover = edited.and_then(|_| self.cover_reader());
        reader.install(&buffer, decorations);
        if let Some(properties) = &properties {
            reader.mount_properties(frontmatter::widget(properties));
        }
        let (steps, code): (Vec<_>, Vec<_>) =
            code.into_iter().partition(|header| header.language == "smd-steps");
        reader.mount_code(code, self.file.parent().and_then(|folder| folder.path()));
        reader.mount_steps(
            steps,
            &step_cards::Context { file: self.file.clone(), format: self.format.clone(), size },
        );
        self.outline.install(text, Some(&buffer), headings);
        let marks = char_anchors(text, anchors)
            .into_iter()
            .map(|(at, source)| (buffer.create_mark(None, &buffer.iter_at_offset(at), true), source))
            .collect();
        self.anchors.replace(marks);
        self.rendered_revision.set(Some(self.revision.get()));
        self.outline_revision.set(Some(self.revision.get()));
        self.graphics.replace(GraphicsPreview::new(
            &self.preview,
            &buffer,
            graphics,
            self.file.clone(),
            self.format.clone(),
            size,
        ));
        if let (Some(previous), Some(graphics)) = (&previous_graphics, self.graphics.borrow().as_ref()) {
            graphics.carry_formulas(previous);
        }
        drop(previous_graphics);
        if self.mode.get() != Mode::Split {
            if let Some(graphics) = self.graphics.borrow().as_ref() {
                graphics.reveal_with_formulas();
            }
        }
        self.load_visible_graphics();
        if self.mode.get() == Mode::Split {
            split_sync::align(self);
        }
        self.update_active_block();
        if let (Some(offset), Some((start, _))) = (edited, self.caret_block()) {
            if let Some(reader) = self.preview.downcast_ref::<decorations::ReaderView>() {
                // Only when the block was on screen: a far edit lets the
                // scroll sync place the page.
                if offset.abs() < self.preview.visible_rect().height().max(1) {
                    reader.jump_keeping(&buffer.iter_at_offset(start), offset);
                    reader.extend_jump(std::time::Duration::from_millis(1200));
                }
            }
        }
        if let Some(cover) = cover {
            self.uncover_when_settled(cover);
        }
        if let Some(anchor) = released {
            // Back to a page released while hidden: where it was read.
            anchor.restore(&self.preview, true);
        }
        if let Some(anchor) = kept {
            if anchor.restore(&self.preview, true) {
                reader.extend_jump(std::time::Duration::from_millis(1200));
            }
        }
        if memory::debugging() {
            eprintln!("memory: Read page built in {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Release what a hidden mode or tab holds once it has stayed hidden a
    /// while: the Read page (buffer, mounted tables, code, pictures and
    /// formulas) is rebuilt on return, Live's rendered formulas and media
    /// are typeset again. The source text and undo history stay.
    fn schedule_release(self: &Rc<Self>) {
        if let Some(timer) = self.release_timer.take() {
            timer.remove();
        }
        let after = std::env::var("SUPERMD_RELEASE_AFTER")
            .ok()
            .and_then(|seconds| seconds.parse().ok())
            .unwrap_or(90);
        let weak = Rc::downgrade(self);
        self.release_timer.replace(Some(glib::timeout_add_seconds_local_once(after, move || {
            if let Some(document) = weak.upgrade() {
                document.release_timer.take();
                document.release_hidden();
            }
        })));
    }

    fn release_hidden(&self) {
        let mut released = false;
        if !self.preview.is_mapped() && self.rendered_revision.get().is_some() {
            if self.preview.vadjustment().is_some_and(|scroll| scroll.value() > 24.0) {
                self.released_anchor.replace(session::reading_anchor(&self.preview));
            }
            if let Some(timer) = self.font_refresh.take() {
                timer.remove();
            }
            self.graphics.take();
            self.anchors.borrow_mut().clear();
            self.split_text.take();
            let reader = self.preview.downcast_ref::<decorations::ReaderView>().unwrap();
            reader.install(&gtk::TextBuffer::new(None), Vec::new());
            self.rendered_revision.set(None);
            self.outline_revision.set(None);
            released = true;
        }
        if !self.editor.is_mapped() {
            if let Some(projection) = self.projection.get() {
                released |= projection.release();
            }
        }
        if released {
            if memory::debugging() {
                eprintln!("memory: released hidden views of {}", self.file.parse_name());
            }
            memory::trim_soon();
        }
    }

    fn reading_size(&self) -> f64 {
        fonts::ReadingFont::get().map_or(fonts::DEFAULT_SIZE, |font| font.size())
    }

    fn refresh_source_outline(&self) {
        if matches!(self.mode.get(), Mode::Read | Mode::Split)
            || self.outline_revision.get() == Some(self.revision.get())
        {
            return;
        }
        let text = self.text();
        let headings = smd_document::rich_presentation(&text)
            .iter()
            .filter_map(|block| heading(block, 0))
            .collect();
        self.outline.install(&text, None, headings);
        self.outline_revision.set(Some(self.revision.get()));
    }

    fn load_visible_graphics(&self) {
        if let Some(preview) = self.graphics.borrow().as_ref() {
            preview.schedule();
        }
    }

    /// Ctrl+C for the note, whatever has focus: the focused text view's
    /// selection, else the selection in the views the mode shows (a table
    /// cell or a code box inside them included), so copying works after a
    /// click on a toolbar button too. Shows a brief "Copied". `false` when
    /// nothing in the note is selected or a text field has focus.
    pub(crate) fn copy_selection(&self, window: &gtk::Window) -> bool {
        let focus = GtkWindowExt::focus(window);
        // Text fields (Find, dialogs) copy on their own.
        if focus.as_ref().is_some_and(|widget| widget.is::<gtk::Text>() || widget.is::<gtk::Editable>()) {
            return false;
        }
        let mut views: Vec<gtk::TextView> = Vec::new();
        if let Some(view) = focus.and_downcast::<gtk::TextView>() {
            views.push(view);
        }
        let shown: &[&gtk::TextView] = match self.mode.get() {
            Mode::Read => &[&self.preview],
            Mode::Live | Mode::Source => &[&self.editor],
            Mode::Split => &[&self.editor, &self.preview],
        };
        for view in shown {
            views.push((*view).clone());
            views.extend(text_views_within(view.upcast_ref()));
        }
        let Some(view) = views.into_iter().find(|view| {
            view.is_mapped() && view.buffer().selection_bounds().is_some_and(|(a, b)| a.offset() != b.offset())
        }) else {
            return false;
        };
        view.emit_copy_clipboard();
        if let Some(host) = self.host() {
            chrome::brief_toast(&host.root, tr("Copied"));
        }
        true
    }

    fn notify(&self, text: &str) {
        if let Some(host) = self.host() {
            chrome::toast(&host.root, text, None::<(&str, fn())>);
        }
    }

    /// Insert an image (or any file) at the caret, like the Qt toolbar's
    /// "Insert image or link". Images outside the note's folder are copied
    /// into its assets (the bundle, for `.smd`).
    fn insert_media(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.choose_file(tr("Insert image or link"), move |file| {
            if let Some(document) = weak.upgrade() {
                editing::insert_files(&document, vec![file]);
                document.refresh_reader();
            }
        });
    }

    /// Ask for a file and hand back its Markdown link, relative to the note.
    fn choose_media(self: &Rc<Self>, title: &str, chosen: impl Fn(String) + 'static) {
        let weak = Rc::downgrade(self);
        self.choose_file(title, move |file| {
            let Some(document) = weak.upgrade() else { return };
            let Some(path) = file.path() else { return };
            let target = document
                .file
                .parent()
                .and_then(|folder| folder.relative_path(&file))
                .unwrap_or(path.clone());
            let target = target.to_string_lossy().replace('\\', "/");
            let target = if target.contains([' ', '(', ')']) { format!("<{target}>") } else { target };
            let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            let image = path
                .extension()
                .and_then(|suffix| suffix.to_str())
                .is_some_and(|suffix| {
                    ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp"]
                        .contains(&suffix.to_ascii_lowercase().as_str())
                });
            let markdown = if image { format!("![{name}]({target})") } else { format!("[{name}]({target})") };
            chosen(markdown);
        });
    }

    fn choose_file(self: &Rc<Self>, title: &str, chosen: impl Fn(gio::File) + 'static) {
        let Some(host) = self.host() else { return };
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(tr("Images")));
        for suffix in ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp"] {
            filter.add_suffix(suffix);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let any = gtk::FileFilter::new();
        any.set_name(Some(tr("All files")));
        any.add_pattern("*");
        filters.append(&any);
        let dialog = gtk::FileDialog::builder()
            .title(title)
            .modal(true)
            .filters(&filters)
            .default_filter(&filter)
            .build();
        if let Some(parent) = self.file.parent() {
            dialog.set_initial_folder(Some(&parent));
        }
        dialog.open(Some(&host.window), gio::Cancellable::NONE, move |result| {
            if let Ok(file) = result {
                chosen(file);
            }
        });
    }

    /// Replace or remove the `occurrence`-th `![…](target)` in the source,
    /// for the image viewer's Replace and Remove (Qt's `supermd-image-edit`).
    fn edit_image(self: &Rc<Self>, target: &str, occurrence: usize, action: &'static str) {
        let text = self.text().to_string();
        let Some((start, end)) = image_link_ranges(&text, target).into_iter().nth(occurrence) else {
            self.notify(tr("Couldn't locate this image in the source. Use Source mode to edit its reference."));
            return;
        };
        let (from, to) = (text[..start].chars().count() as i32, text[..end].chars().count() as i32);
        if action == "remove" {
            // Take the whole line when the image stood alone on it.
            let line_start = text[..start].rfind('\n').map_or(0, |at| at + 1);
            let line_end = text[end..].find('\n').map_or(text.len(), |at| end + at);
            let alone = text[line_start..start].trim().is_empty() && text[end..line_end].trim().is_empty();
            let (from, to) = if alone && line_end < text.len() {
                (text[..line_start].chars().count() as i32, text[..line_end + 1].chars().count() as i32)
            } else {
                (from, to)
            };
            let source = &self.source;
            source.begin_user_action();
            source.delete(&mut source.iter_at_offset(from), &mut source.iter_at_offset(to));
            source.end_user_action();
            self.refresh_reader();
            self.notify(tr("Removed the image. Undo brings it back."));
            return;
        }
        let alt = text[start..end]
            .strip_prefix("![")
            .and_then(|rest| rest.split_once("]("))
            .map(|(alt, _)| alt.to_owned())
            .unwrap_or_default();
        let weak = Rc::downgrade(self);
        let expected = text[start..end].to_owned();
        self.choose_media(tr("Replace image"), move |markdown| {
            let Some(document) = weak.upgrade() else { return };
            let source = &document.source;
            let mut first = source.iter_at_offset(from);
            let mut last = source.iter_at_offset(to);
            // The note may have changed while the chooser was open.
            if source.text(&first, &last, true).as_str() != expected {
                document.notify(tr("The note changed; the image was not replaced."));
                return;
            }
            let markdown = match (alt.is_empty(), markdown.strip_prefix("![").and_then(|rest| rest.split_once("]("))) {
                (false, Some((_, link))) => format!("![{alt}]({link}"),
                _ => markdown,
            };
            source.begin_user_action();
            source.delete(&mut first, &mut last);
            source.insert(&mut first, &markdown);
            source.end_user_action();
            document.refresh_reader();
        });
    }

    /// Where each rendered block starts now: (reader offset, source offset).
    fn anchors(&self) -> Vec<(i32, i32)> {
        self.anchors
            .borrow()
            .iter()
            .filter(|(mark, _)| !mark.is_deleted())
            .filter_map(|(mark, source)| Some((mark.buffer()?.iter_at_mark(mark).offset(), *source)))
            .collect()
    }

    /// The source offset (in characters) of the first block below the
    /// middle of the reader, where Read mode inserts pictures.
    fn block_after_view(&self) -> Option<i32> {
        let rect = self.preview.visible_rect();
        let (middle, _) = self.preview.line_at_y(rect.y() + rect.height() / 2);
        self.anchors().into_iter().find(|(at, _)| *at > middle.offset()).map(|(_, source)| source)
    }

    pub(crate) fn source_text(&self) -> String {
        self.text().to_string()
    }

    pub(crate) fn source_buffer(&self) -> gtk::TextBuffer {
        self.source.clone()
    }

    /// Re-render a visible reader after a programmatic source change.
    pub(crate) fn refresh_reader(&self) {
        if self.preview.is_mapped() && self.rendered_revision.get() != Some(self.revision.get()) {
            self.render();
        }
    }

    pub(crate) fn notify_text(&self, text: &str) {
        self.notify(text);
    }

    /// Qt's "Fix LaTeX": review validated LaTeX and Markdown repairs.
    fn review_latex(self: &Rc<Self>) {
        if let Some(host) = self.host() {
            repair_panel::present(self, &host.root);
        }
    }

    fn share(self: &Rc<Self>) {
        self.choose_export_as(true);
    }

    /// Write the note to a new file and open that copy, as Qt's "Save as".
    fn save_as(self: &Rc<Self>) {
        let Some(host) = self.host() else { return };
        let dialog = gtk::FileDialog::builder()
            .title(tr("Save note as"))
            .modal(true)
            .accept_label(tr("Save"))
            .build();
        if let Some(name) = self.file.basename() {
            dialog.set_initial_name(Some(&name.to_string_lossy()));
        }
        if let Some(parent) = self.file.parent() {
            dialog.set_initial_folder(Some(&parent));
        }
        let weak = Rc::downgrade(self);
        dialog.save(Some(&host.window), gio::Cancellable::NONE, move |result| {
            let (Some(document), Ok(file)) = (weak.upgrade(), result) else { return };
            if file.equal(&document.file) {
                document.save();
                return;
            }
            let text = document.text().to_string();
            let format = document.format.clone();
            let source = document.file.path();
            let weak = Rc::downgrade(&document);
            glib::spawn_future_local(async move {
                let target = file.clone();
                let result = gio::spawn_blocking(move || save_copy(&target, source, text, format))
                    .await
                    .unwrap_or_else(|_| Err(String::new()));
                let Some(document) = weak.upgrade() else { return };
                match result {
                    Ok(()) => {
                        if let Some(host) = document.host() {
                            host.add(&file, None);
                        }
                    }
                    Err(error) => document.notify(&trf!("Could not save a copy. {error}", error = error)),
                }
            });
        });
    }

    /// First save of an Untitled note: ask where, in the new-note folder.
    fn save_untitled(self: &Rc<Self>) {
        let Some(host) = self.host() else { return };
        let dialog = gtk::FileDialog::builder()
            .title(tr("Save note"))
            .modal(true)
            .accept_label(tr("Save"))
            .initial_folder(&session::new_note_folder())
            .build();
        if let Some(name) = self.file.basename() {
            dialog.set_initial_name(Some(&name.to_string_lossy()));
        }
        let weak = Rc::downgrade(self);
        dialog.save(Some(&host.window), gio::Cancellable::NONE, move |result| {
            let (Some(document), Ok(file)) = (weak.upgrade(), result) else { return };
            let content = document.text().to_string();
            match document.format.encode(&content).and_then(|bytes| {
                file.replace_contents(&bytes, None, false, gio::FileCreateFlags::NONE, gio::Cancellable::NONE)
                    .map_err(|error| error.to_string())
            }) {
                Ok(etag) if file.equal(&document.file) => {
                    session::forget_untitled(&file);
                    document.untitled.set(false);
                    crate::tabs::active_note_changed();
                    document.etag.replace(etag);
                    document.saved.replace(content);
                    recent::remember(&file);
                    session::schedule();
                    document.notify(tr("Note saved"));
                }
                Ok(_) => {
                    // Its images follow it to the folder it was saved in. They
                    // are read from its text, so a note restored from drafts
                    // after a restart takes them too.
                    if let (Some(from), Some(to)) = (document.file.parent().and_then(|dir| dir.path()), file.parent().and_then(|dir| dir.path())) {
                        let mut others = Vec::new();
                        crate::tabs::each_document(|other| {
                            if !std::ptr::eq(other, &*document) {
                                others.push(other.text().to_string());
                            }
                        });
                        let pictures = editing::untitled_pictures(&from, &content, &others);
                        if let Err(error) = editing::move_assets(&from, &to, &pictures) {
                            document.notify(&trf!("Could not move the note’s images. {error}", error = error));
                        }
                    }
                    // Mark the text saved so the tab closes without asking.
                    document.saved.replace(content);
                    if let Some(host) = document.host() {
                        host.replace_untitled(&document, &file);
                    }
                }
                Err(error) => document.notify(&trf!("Could not save note. {error}", error = error)),
            }
        });
    }

    /// A note another program changed reloads when it has no unsaved edits
    /// (as Android and Windows do). With edits, the conflict banner offers
    /// "Reload from disk" or "Keep mine" and stays until one is chosen;
    /// autosave waits meanwhile, so neither version is lost.
    pub(crate) fn check_disk(&self) {
        if self.saving.get() || session::is_untitled(&self.file) {
            return;
        }
        let Some(known) = self.etag.borrow().clone() else { return };
        let Ok(info) = self.file.query_info("etag::value", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE) else {
            return;
        };
        let Some(now) = info.etag().filter(|now| *now != known) else {
            return;
        };
        if self.is_dirty() {
            // Already raised for this version of the file.
            if self.conflict.borrow().as_ref() != Some(&now) {
                if let Some(pending) = self.autosave.take() {
                    pending.remove();
                }
                self.set_conflict(Some(now));
            }
            return;
        }
        self.reload();
    }

    /// `check_disk` once a burst of file events (or the current edit) is over.
    fn check_disk_later(self: &Rc<Self>) {
        if let Some(pending) = self.disk_check.take() {
            pending.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            if let Some(document) = weak.upgrade() {
                document.disk_check.replace(None);
                document.check_disk();
            }
        });
        self.disk_check.replace(Some(id));
    }

    fn watch_disk(self: &Rc<Self>) {
        if session::is_untitled(&self.file) {
            return;
        }
        let Ok(monitor) = self.file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) else {
            return;
        };
        let weak = Rc::downgrade(self);
        monitor.connect_changed(move |_, _, _, event| {
            if matches!(
                event,
                gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::Changed
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::Renamed
                    | gio::FileMonitorEvent::MovedIn
            ) {
                if let Some(document) = weak.upgrade() {
                    document.check_disk_later();
                }
            }
        });
        self.disk_monitor.replace(Some(monitor));
    }

    pub(crate) fn conflicted(&self) -> bool {
        self.conflict.borrow().is_some()
    }

    fn set_conflict(&self, version: Option<glib::GString>) {
        let raised = version.is_some();
        let was = self.conflict.replace(version).is_some();
        self.conflict_bar.set_reveal_child(raised);
        if raised && !was {
            self.conflict_bar.announce(
                tr("Another program changed this note while you were editing. Reload its version, or keep yours and save over it."),
                gtk::AccessibleAnnouncementPriority::High,
            );
        }
        if let Some(host) = self.host() {
            host.refresh_conflict_badges();
        }
    }

    /// Load the file's current text in place of the buffer's.
    fn reload(&self) -> bool {
        let Ok((text, etag, _)) = note::Format::open(&self.file) else { return false };
        self.etag.replace(etag);
        self.saved.replace(text.clone());
        self.source.set_enable_undo(false);
        self.source.set_text(&text);
        self.source.set_enable_undo(true);
        // Read shows the new text now, not at the next mode or tab change.
        self.refresh_reader();
        if self.conflicted() {
            self.set_conflict(None);
        }
        true
    }

    /// "Reload from disk": the other program's version replaces the unsaved
    /// edits, which are first kept as a recovered copy (one click opens it).
    fn reload_from_disk(self: &Rc<Self>) {
        let mine = self.text().to_string();
        let copy = if mine == *self.saved.borrow() {
            None
        } else {
            match recover_copy(&self.file, &mine) {
                Ok(copy) => Some(copy),
                Err(error) => {
                    self.notify(&trf!("Could not keep a copy of your edits, so the note was not reloaded. {error}", error = error));
                    return;
                }
            }
        };
        if !self.reload() {
            self.notify(tr("Could not reload the note from disk."));
            return;
        }
        let (Some(copy), Some(host)) = (copy, self.host()) else { return };
        let target = Rc::downgrade(&host);
        let close = Rc::new(RefCell::new(None::<chrome::Close>));
        let hide = close.clone();
        let dismiss = chrome::toast(
            &host.root,
            tr("Reloaded from disk. Your edits are kept in a recovered copy."),
            Some((tr("Open copy"), move || {
                if let Some(close) = hide.borrow_mut().take() {
                    close();
                }
                if let Some(host) = target.upgrade() {
                    host.add(&copy, None);
                }
            })),
        );
        close.replace(Some(dismiss));
        glib::timeout_add_local_once(std::time::Duration::from_secs(12), move || {
            if let Some(close) = close.borrow_mut().take() {
                close();
            }
        });
    }

    /// "Keep mine": the next save writes over the other program's version
    /// (seen when the conflict was raised; a newer change raises it again).
    fn keep_mine(self: &Rc<Self>) {
        let Some(version) = self.conflict.borrow().clone() else { return };
        self.etag.replace(Some(version));
        self.set_conflict(None);
        if self.is_dirty() {
            self.autosave_later();
        }
    }

    /// Unsaved text from the previous session, over the file's own.
    fn apply_draft(&self, draft: &str) {
        if draft == self.text().as_str() {
            return;
        }
        self.source.set_enable_undo(false);
        self.source.set_text(draft);
        self.source.set_enable_undo(true);
    }

    fn host(&self) -> Option<Rc<tabs::Window>> {
        self.owner.borrow().upgrade()
    }

    fn open_heading(&self, heading: &str) {
        if heading.trim().is_empty() {
            return;
        }
        let text = self.text();
        let blocks = smd_document::rich_presentation_html(&text);
        if let Some((index, byte)) = reference_target(&blocks, &text, heading.trim()) {
            if reveal_sections(&blocks, index, &mut self.details_toggled.borrow_mut()) {
                self.rendered_revision.set(None);
            }
            self.open_offset(text[..byte].chars().count());
            return;
        }
        if heading.trim().starts_with('^') {
            self.notify(tr("Linked block not found."));
            return;
        }
        if self.preview.is_mapped() && self.rendered_revision.get() != Some(self.revision.get()) {
            self.render();
        } else {
            self.refresh_source_outline();
        }
        if !self
            .outline
            .open_heading(heading, &self.editor, &self.preview, |offset| {
                self.projection
                    .get()
                    .map_or(offset, |projection| projection.to_view(offset))
            })
        {
            self.notify(tr("Linked heading not found."));
        }
    }

    /// Scroll the reader (or the editor) to a source offset.
    fn open_offset(&self, offset: usize) {
        if self.preview.is_mapped() {
            if self.rendered_revision.get() != Some(self.revision.get()) {
                self.render();
            }
            let at = self.anchors().into_iter().take_while(|(_, source)| *source <= offset as i32).last().map_or(0, |(at, _)| at);
            if let Some(reader) = self.preview.downcast_ref::<decorations::ReaderView>() {
                let target = self.preview.buffer().iter_at_offset(at);
                reader.reveal_code(&target);
                reader.jump(&target, 0.06);
            }
        } else if self.editor.is_mapped() {
            let at = self.projection.get().map_or(offset as i32, |projection| projection.to_view(offset as i32));
            let buffer = self.editor.buffer();
            let iter = buffer.iter_at_offset(at);
            buffer.place_cursor(&iter);
            self.editor.grab_focus();
            if let Some(reader) = self.editor.downcast_ref::<decorations::ReaderView>() {
                reader.jump(&iter, 0.06);
            }
        }
    }

    fn reveal_linked_heading(self: &Rc<Self>, heading: String) {
        if heading.trim().is_empty() {
            return;
        }
        let view = match self.mode.get() {
            Mode::Read | Mode::Split => &self.preview,
            Mode::Live | Mode::Source => &self.editor,
        };
        let target = Rc::downgrade(self);
        view.add_tick_callback(move |_, _| {
            if let Some(document) = target.upgrade() {
                document.open_heading(&heading);
            }
            glib::ControlFlow::Break
        });
    }

    fn follow_link(self: &Rc<Self>, href: &str) {
        if let Some(index) = href.strip_prefix(DETAILS_LINK).and_then(|index| index.parse().ok()) {
            // A `<details>` summary: show or hide its section.
            let mut toggled = self.details_toggled.borrow_mut();
            if !toggled.remove(&index) {
                toggled.insert(index);
            }
            drop(toggled);
            self.render();
            return;
        }
        let Some(host) = self.host() else { return };
        if chrome::modal_open(&host.root) || !host.is_active(self) {
            return;
        }
        let request = self.link_request.get().wrapping_add(1);
        self.link_request.set(request);
        match links::Destination::parse(href) {
            Some(links::Destination::External(uri)) => {
                let target = Rc::downgrade(self);
                gtk::UriLauncher::new(&uri).launch(
                    Some(&host.window),
                    gio::Cancellable::NONE,
                    move |result| {
                        if let (Err(error), Some(document)) = (result, target.upgrade()) {
                            document.notify(&trf!("Could not open link. {error}", error = error));
                        }
                    },
                );
            }
            Some(links::Destination::Heading(heading)) => self.reveal_linked_heading(heading),
            Some(links::Destination::Note { relative, heading }) => {
                let Some(source) = self.file.path() else {
                    return;
                };
                let Some(root) = self
                    .workspace_location
                    .borrow()
                    .as_ref()
                    .and_then(|loc| loc.root.path())
                    .or_else(|| source.parent().map(std::path::Path::to_path_buf))
                else {
                    return;
                };
                // A linked picture in the workspace opens in the viewer (a GIF
                // animates). Other files are never launched from a note: a
                // downloaded note could otherwise run a script beside it.
                if let Some(path) = links::resolve_file(&source, &root, &relative) {
                    crate::diagram_viewer::open_picture(&host.root, path);
                    return;
                }
                let target = Rc::downgrade(self);
                let window = Rc::downgrade(&host);
                glib::spawn_future_local(async move {
                    let workspace = root.clone();
                    // A missing `[[New note]]` is created beside this one,
                    // as Obsidian does.
                    let path = gio::spawn_blocking(move || {
                        links::resolve_link(&source, &workspace, &relative).map(Ok).or_else(|| {
                            let path = links::new_note_path(&source, &relative)?;
                            Some(links::create_note(&path).map(|_| path))
                        })
                    })
                    .await
                    .ok()
                    .flatten();
                    let (Some(document), Some(host)) = (target.upgrade(), window.upgrade()) else {
                        return;
                    };
                    if document.link_request.get() != request || !host.is_active(&document) {
                        return;
                    }
                    let path = match path {
                        Some(Ok(path)) => path,
                        Some(Err(error)) => {
                            document.notify(&trf!("Could not create the note. {error}", error = error));
                            return;
                        }
                        None => {
                            document.notify(tr("Could not find the linked note in this workspace."));
                            return;
                        }
                    };
                    let mut location = workspace::Location::new(gio::File::for_path(root));
                    if let Some(folder) = path.parent() {
                        location.folder = gio::File::for_path(folder);
                    }
                    if host.add(&gio::File::for_path(path), Some(location)) {
                        if let Some(target) = host.selected_document() {
                            target.reveal_linked_heading(heading);
                        }
                    }
                });
            }
            None => self.notify(tr("This link format is unsupported.")),
        }
    }

    /// Write an existing note shortly after typing stops, as Qt does when
    /// "Autosave existing notes" is on (the default). Untitled notes wait
    /// for a file to be chosen; their text is kept as a session draft.
    fn autosave_later(self: &Rc<Self>) {
        if self.untitled.get() || self.conflicted() || !session::autosaves() {
            return;
        }
        if let Some(pending) = self.autosave.take() {
            pending.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
            if let Some(document) = weak.upgrade() {
                document.autosave.replace(None);
                if document.is_dirty() {
                    document.write(false);
                }
            }
        });
        self.autosave.replace(Some(id));
    }

    fn save(self: &Rc<Self>) {
        if let Some(pending) = self.autosave.take() {
            pending.remove();
        }
        self.write(true);
    }

    fn write(self: &Rc<Self>, announce: bool) {
        if self.untitled.get() {
            self.save_untitled();
            return;
        }
        if self.conflicted() {
            if announce {
                self.notify(tr("Choose Reload from disk or Keep mine before saving."));
            }
            return;
        }
        if self.saving.replace(true) {
            return;
        }
        let content = self.text().to_string();
        let weak = Rc::downgrade(self);
        let format = self.format.clone();
        glib::spawn_future_local(async move {
            let (content, bytes) = gio::spawn_blocking(move || {
                let bytes = format.encode(&content);
                (content, bytes)
            })
            .await
            .expect("encoding a note should not panic");
            if let Some(document) = weak.upgrade() {
                match bytes {
                    Ok(bytes) => document.write_note(content, bytes, announce),
                    Err(error) => {
                        document.saving.set(false);
                        document.notify(&trf!("Could not save note. {error}", error = error));
                    }
                }
            }
        });
    }

    fn write_note(self: &Rc<Self>, content: String, bytes: Vec<u8>, announce: bool) {
        let weak = Rc::downgrade(self);
        self.file.replace_contents_async(
            bytes,
            self.etag.borrow().as_deref(),
            true,
            gio::FileCreateFlags::NONE,
            gio::Cancellable::NONE,
            move |result| {
                let Some(document) = weak.upgrade() else {
                    return;
                };
                document.saving.set(false);
                match result {
                    Ok((_, etag)) => {
                        document.etag.replace(etag);
                        document.saved.replace(content);
                        if announce {
                            document.notify(tr("Note saved"));
                        }
                        // Edits made while writing get their own autosave.
                        if document.is_dirty() {
                            document.autosave_later();
                        }
                    }
                    Err((_, error)) => {
                        // Another program wrote first: raise the conflict
                        // instead of a bare failure.
                        if error.matches(gio::IOErrorEnum::WrongEtag) {
                            document.check_disk();
                            if document.conflicted() {
                                return;
                            }
                        }
                        document.notify(&trf!("Could not save note. {error}", error = error));
                    }
                }
            },
        );
    }

    fn confirm_close(&self, discard: impl FnOnce() + 'static) {
        let Some(host) = self.host() else { return };
        chrome::prompt(
            &host.root,
            tr("Discard unsaved changes?"),
            tr("Your edits have not been saved to the file."),
            Some((tr("Discard changes"), discard)),
        );
    }
}

/// The banner above a note whose file changed on disk under unsaved edits:
/// what happened, and the two ways out. Hidden until a conflict.
fn conflict_banner() -> (gtk::Revealer, gtk::Button, gtk::Button) {
    let icon = gtk::Image::from_icon_name("smd-info-symbolic");
    icon.set_pixel_size(22);
    icon.set_valign(gtk::Align::Center);
    icon.add_css_class("conflict-icon");
    let title = gtk::Label::builder()
        .label(tr("Changed on disk"))
        .xalign(0.0)
        .css_classes(["conflict-title"])
        .build();
    let detail = gtk::Label::builder()
        .label(tr("Another program changed this note while you were editing. Reload its version, or keep yours and save over it."))
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .css_classes(["conflict-detail"])
        .build();
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(&title);
    text.append(&detail);
    let keep = gtk::Button::with_label(tr("Keep mine"));
    keep.add_css_class("pill");
    keep.add_css_class("conflict-keep");
    let reload = gtk::Button::with_label(tr("Reload from disk"));
    reload.add_css_class("pill");
    reload.add_css_class("conflict-reload");
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_valign(gtk::Align::Center);
    actions.append(&keep);
    actions.append(&reload);
    let banner = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    banner.add_css_class("conflict-banner");
    banner.set_accessible_role(gtk::AccessibleRole::Alert);
    banner.append(&icon);
    banner.append(&text);
    banner.append(&actions);
    let bar = gtk::Revealer::builder()
        .child(&banner)
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .transition_duration(220)
        .reveal_child(false)
        .build();
    (bar, keep, reload)
}

fn recovered_folder() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("reze-test-recovered-{}", std::process::id()));
    }
    app_dirs::data().join("recovered")
}

/// Keep unsaved edits that "Reload from disk" replaces, in the data folder's
/// `recovered` folder, named after the note and the time.
fn recover_copy(file: &gio::File, text: &str) -> Result<gio::File, String> {
    let folder = recovered_folder();
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let path = file.path().unwrap_or_default();
    let stem = path.file_stem().map_or_else(|| "Note".into(), |stem| stem.to_string_lossy().into_owned());
    let stamp = glib::DateTime::now_local()
        .and_then(|now| now.format("%Y-%m-%d %H.%M.%S"))
        .map_or_else(|_| "edits".into(), |stamp| stamp.to_string());
    let mut target = folder.join(format!("{stem} (edits {stamp}).md"));
    let mut n = 2;
    while target.exists() {
        target = folder.join(format!("{stem} (edits {stamp} {n}).md"));
        n += 1;
    }
    std::fs::write(&target, text).map_err(|error| error.to_string())?;
    Ok(gio::File::for_path(target))
}

/// The content-zoom slider in the mode bar, if there is one.
fn zoom_slider(root: &gtk::Widget) -> Option<gtk::Widget> {
    if root.has_css_class("content-zoom-slider") {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(found) = zoom_slider(&widget) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

fn text_view(editable: bool) -> gtk::TextView {
    let view = decorations::ReaderView::new();
    view.set_editable(editable);
    view.set_cursor_visible(editable);
    view.set_monospace(editable);
    view.set_left_margin(44);
    view.set_right_margin(44);
    view.set_top_margin(if editable { 26 } else { 22 });
    view.set_bottom_margin(if editable { 65 } else { 340 });
    view.set_pixels_inside_wrap(5);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.add_css_class(if editable {
        "document-source"
    } else {
        "document-read"
    });
    view
}

/// The Ctrl+P `>` commands: existing actions under their menu labels.
fn palette_commands() -> Vec<quick_switcher::Candidate> {
    use quick_switcher::Candidate;
    let mut commands = vec![
        Candidate::command(tr("Export PDF…"), "note.export-pdf", String::new()),
        Candidate::command(tr("Share note"), "note.share", String::new()),
        Candidate::command(tr("Review LaTeX repairs"), "note.latex-repair", String::new()),
        Candidate::command(tr("Toggle light and dark theme"), "note.toggle-theme", String::new()),
        Candidate::command(tr("Move to new window"), "win.detach-tab", String::new()),
        Candidate::command(tr("Insert image or file…"), "note.insert-media", String::new()),
    ];
    for shortcut in shortcuts::SHORTCUTS {
        if matches!(shortcut.id, "quick_switcher" | "find_next" | "find_previous" | "redo") || shortcut.id.starts_with("tab_") {
            continue;
        }
        commands.push(Candidate::command(tr(shortcut.label), shortcut.action, shortcuts::hint(shortcut.id)));
    }
    commands
}

/// Words, characters (without line breaks) and reading minutes at 200
/// words a minute, for the note menu.
fn note_counts(text: &str) -> (usize, usize, usize) {
    let words = text.split_whitespace().filter(|word| word.chars().any(char::is_alphanumeric)).count();
    let characters = text.chars().filter(|c| *c != '\n' && *c != '\r').count();
    let minutes = if words == 0 { 0 } else { words.div_ceil(200) };
    (words, characters, minutes)
}

/// Save As to another file: a Reze bundle (`.smd`, `.fmd`, `.reze`) keeps
/// the note's own pictures and takes in the ones it links; Markdown from a
/// bundle puts its pictures in an `assets` folder beside it.
fn save_copy(target: &gio::File, source: Option<std::path::PathBuf>, text: String, format: note::Format) -> Result<(), String> {
    let path = target.path();
    let bundle_target = path.as_ref().and_then(|path| path.extension()).and_then(|suffix| suffix.to_str()).is_some_and(|suffix| {
        ["smd", "fmd", "reze"].iter().any(|kind| suffix.eq_ignore_ascii_case(kind))
    });
    let has_assets = !format.assets().is_empty();
    if let (Some(path), Some(source)) = (path.as_ref(), source.as_ref()) {
        if bundle_target {
            return bundle::write(path, source, text, format, bundle::Export::Portable);
        }
        if has_assets {
            return bundle::write(path, source, text, format, bundle::Export::Markdown);
        }
    }
    let bytes = match (&format, bundle_target) {
        (note::Format::Portable { .. }, false) => text.into_bytes(),
        _ => format.encode(&text)?,
    };
    target
        .replace_contents(&bytes, None, false, gio::FileCreateFlags::NONE, gio::Cancellable::NONE)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn engine_path() -> Option<PathBuf> {
    std::env::var_os("SUPERMD_ENGINE_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            app_dirs::installed("smd-engine")
        })
        .filter(|path| path.is_file())
}

fn document_pane(view: &gtk::TextView) -> gtk::ScrolledWindow {
    let pane = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(view)
        .build();
    // Prose wraps to the pane. Wide tables scroll inside their own widgets.
    pane.hadjustment().connect_value_changed(|scroll| {
        if scroll.value() != scroll.lower() {
            scroll.set_value(scroll.lower());
        }
    });
    let input = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::KINETIC,
    );
    input.set_propagation_phase(gtk::PropagationPhase::Capture);
    let adjustment = pane.vadjustment();
    let target = view.downgrade();
    // At a scroll speed other than 100% the pane moves itself, so GTK's
    // kinetic glide never runs; ours continues from the lift-off speed.
    let glide = momentum::Momentum::new();
    let stopping = glide.clone();
    input.connect_scroll(move |controller, _, dy| {
        stopping.stop();
        if let Some(reader) = target.upgrade().and_downcast::<decorations::ReaderView>() {
            reader.cancel_jump();
        }
        let speed = momentum::speed();
        if controller.unit() == gdk::ScrollUnit::Surface && speed != 1.0 {
            momentum::nudge(&adjustment, dy * speed);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    let adjustment = pane.vadjustment();
    let surface = pane.downgrade();
    input.connect_decelerate(move |_, _, velocity| {
        let speed = momentum::speed();
        if let Some(pane) = surface.upgrade().filter(|_| speed != 1.0) {
            let adjustment = adjustment.clone();
            glide.start(&pane, velocity * speed, move |delta| momentum::nudge(&adjustment, delta));
        }
    });
    view.add_controller(input);
    pane
}

/// Block anchors with their source byte turned into a character offset.
fn char_anchors(text: &str, anchors: Vec<(i32, usize)>) -> Vec<(i32, i32)> {
    let (mut chars, mut byte) = (0i32, 0usize);
    let mut out = Vec::with_capacity(anchors.len());
    for (reader, source) in anchors {
        if source < byte {
            continue;
        }
        let Some(between) = text.get(byte..source) else { continue };
        chars += between.chars().count() as i32;
        byte = source;
        out.push((reader, chars));
    }
    out
}

/// The link a `<details>` summary carries: `follow_link` toggles section N.
pub(crate) const DETAILS_LINK: &str = "reze-details:";
/// Foldable callouts share the details toggles, numbered from here.
const CALLOUT_FOLDS: usize = 1 << 20;

/// A foldable callout's first block with a chevron after its title; folded,
/// the title alone (the first paragraph shares the title's block).
fn fold_callout_title(runs: &[smd_document::Run], open: bool) -> Vec<smd_document::Run> {
    let chevron = if open { "\u{2002}▾" } else { "\u{2002}▸" };
    let mut out = Vec::with_capacity(runs.len() + 1);
    for (index, run) in runs.iter().enumerate() {
        if let Some(at) = run.text.find('\n') {
            let mut title = run.clone();
            title.text = format!("{}{chevron}", &run.text[..at]);
            out.push(title);
            if open {
                let mut rest = run.clone();
                rest.text = run.text[at..].to_string();
                out.push(rest);
                out.extend(runs[index + 1..].iter().cloned());
            }
            return out;
        }
        out.push(run.clone());
    }
    if let Some(last) = out.last_mut() {
        last.text.push_str(chevron);
    }
    out
}

fn preview_buffer(
    blocks: &[smd_document::Block],
    reading_size: f64,
    properties: bool,
    separated: bool,
) -> (
    gtk::TextBuffer,
    Vec<GraphicRange>,
    Vec<decorations::Decoration>,
    Vec<outline::Heading>,
    Vec<decorations::CodeHeader>,
    Vec<(i32, usize)>,
) {
    preview_buffer_with(blocks, reading_size, properties, separated, &Default::default())
}

/// `toggled`: the `<details>` sections (by order) shown or hidden against
/// their default (`<details open>` starts shown, others hidden).
fn preview_buffer_with(
    blocks: &[smd_document::Block],
    reading_size: f64,
    properties: bool,
    separated: bool,
    toggled: &std::collections::HashSet<usize>,
) -> (
    gtk::TextBuffer,
    Vec<GraphicRange>,
    Vec<decorations::Decoration>,
    Vec<outline::Heading>,
    Vec<decorations::CodeHeader>,
    Vec<(i32, usize)>,
) {
    use decorations::{CodeHeader, Decoration, Kind};
    use reader_layout::{Flow, Gap};
    let em = reading_size;
    let leading = fonts::ReadingFont::get().map_or(fonts::DEFAULT_LEADING, |font| font.line_height());
    let metrics = reader_layout::Metrics::new(em);
    let buffer = gtk::TextBuffer::new(None);
    let table = buffer.tag_table();
    // Created first, so every later tag overrides it.
    // Manrope's `liga` turns "(c)" into ©, "->" into → and "--" into a dash,
    // which changes what notes say.
    let body = gtk::TextTag::builder()
        .line_height(metrics.line_factor(leading) as f32)
        .font_features("liga 0")
        .build();
    let bold = gtk::TextTag::builder().weight(700).build();
    let italic = gtk::TextTag::builder().style(pango::Style::Italic).build();
    let strike = gtk::TextTag::builder().strikethrough(true).build();
    // The rounded well behind inline code is drawn by `ReaderView`.
    let code = gtk::TextTag::builder()
        .name("inline-code")
        .family(reader_layout::MONO)
        .scale(0.9)
        .build();
    // A no-break space each side of inline code: the well's .38em padding.
    let code_pad = gtk::TextTag::builder()
        .name("code-pad")
        .letter_spacing((0.12 * em * f64::from(pango::SCALE)) as i32)
        .build();
    let cell_slot = gtk::TextTag::builder()
        .name("cell-slot")
        .size_points(1.0)
        .left_margin(8)
        .right_margin(8)
        .accumulative_margin(true)
        .build();
    // highlight.js's colours (`--syn-*`) for code blocks.
    let surface = crate::appearance::Skin::role("surface");
    let dark = 0.2126 * surface.red() + 0.7152 * surface.green() + 0.0722 * surface.blue() < 0.5;
    let syntax_tags: std::collections::HashMap<syntax::Kind, gtk::TextTag> = syntax::KINDS
        .iter()
        .map(|&kind| {
            let tag = gtk::TextTag::new(None);
            if kind == syntax::Kind::Comment {
                if dark {
                    tag.set_foreground_rgba(Some(&crate::appearance::Skin::role("muted")));
                } else {
                    tag.set_foreground(Some("#5d6675"));
                }
                tag.set_style(pango::Style::Italic);
            } else {
                tag.set_foreground(Some(syntax::color(kind, dark)));
            }
            (kind, tag)
        })
        .collect();
    // Keeps a dash on the line of the word before it, as Chromium does.
    let dash_glue = gtk::TextTag::builder().allow_breaks(false).build();
    // Code wraps to the column (never scrolls sideways); a wrapped row
    // hangs two characters in from its line's start, so continuations read
    // as such. Copying gives the original lines: the wrap is only drawn.
    let code_block = gtk::TextTag::builder()
        .family(reader_layout::MONO)
        .scale(0.88)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(18 + reader_layout::CODE_HANG)
        .indent(-reader_layout::CODE_HANG)
        .right_margin(18)
        .accumulative_margin(true)
        .build();
    let math_source = gtk::TextTag::builder().family(reader_layout::MONO).build();
    let rule_line = gtk::TextTag::builder().scale(0.08).line_height(1.0).build();
    let quote = gtk::TextTag::builder()
        .accumulative_margin(true)
        .left_margin(23)
        .right_margin(20)
        .build();
    let display_math = gtk::TextTag::builder()
        .name("display-graphic")
        .justification(gtk::Justification::Center)
        .line_height(1.0)
        .build();
    // Tables and the properties card are widgets: the reading line height
    // would otherwise add half-leading around their whole height.
    let widget_line = gtk::TextTag::builder().line_height(1.0).build();
    // Chromium's disc is about .36em across; Manrope's bullet is smaller.
    // The larger bullet must not set the line box: Pango multiplies each
    // run's own font height by the line-height factor, so a full factor
    // here would make every item's first line 1.4 times as tall.
    // Chromium's hollow `circle` marker is a hairline ring; Manrope's ◦ at
    // its regular weight reads as a bold "o", so it is drawn at the
    // thinnest weight (advance unchanged, so the hanging indent holds).
    let hollow_tag = gtk::TextTag::builder().weight(200).build();
    let bullet_tag = gtk::TextTag::builder()
        .scale(reader_layout::BULLET_SCALE)
        .line_height(0.5)
        .rise(-(em * 0.06 * f64::from(pango::SCALE)) as i32)
        .build();
    // A task's `☐`/`☑` keeps its place in the text but is drawn as a box
    // (`decorations::draw_task`); a done item's text is muted.
    let task_glyph = gtk::TextTag::builder()
        .scale(metrics.task_glyph_scale())
        .line_height(0.5)
        // Pango reads a zero alpha as "not set"; this is the least it draws.
        .foreground_rgba(&gdk::RGBA::new(0.0, 0.0, 0.0, 2.0 / 65535.0))
        .build();
    let task_done = gtk::TextTag::builder()
        .foreground_rgba(&crate::appearance::Skin::role("muted"))
        .build();
    // `.code-disclosure > summary` spans the box; the copy button sits 8 px in.
    let code_header = gtk::TextTag::builder()
        .left_margin(8)
        .right_margin(8)
        .accumulative_margin(true)
        .line_height(1.0)
        .build();
    let mut code_headers = Vec::new();
    let callout_title = gtk::TextTag::builder()
        .scale(0.89)
        .weight(820)
        .build();
    // Room for the 1.15em icon and its .5em gap (`.callout-title::before`).
    let callout_title_indent = gtk::TextTag::builder()
        .indent((1.65 * 0.89 * em).round() as i32)
        .build();
    // `<sub>`/`<sup>` from raw HTML, as a browser draws them.
    let sub_tag = gtk::TextTag::builder()
        .scale(0.75)
        .rise(-(0.2 * em * f64::from(pango::SCALE)) as i32)
        .build();
    let sup_tag = gtk::TextTag::builder()
        .scale(0.75)
        .rise((0.36 * em * f64::from(pango::SCALE)) as i32)
        .build();
    // A `<details>` summary: its disclosure triangle and text.
    let summary_tag = gtk::TextTag::builder().weight(650).build();
    let chevron_tag = gtk::TextTag::builder()
        .foreground_rgba(&crate::appearance::Skin::role("primary"))
        .scale(0.9)
        .build();
    for tag in [
        &body,
        &bold,
        &italic,
        &strike,
        &code,
        &code_block,
        &math_source,
        &rule_line,
        &quote,
        &display_math,
        &widget_line,
        &callout_title,
        &callout_title_indent,
        &code_header,
        &bullet_tag,
        &hollow_tag,
        &task_done,
        &task_glyph,
        &code_pad,
        &dash_glue,
        &cell_slot,
        &sub_tag,
        &sup_tag,
        &summary_tag,
        &chevron_tag,
    ] {
        table.add(tag);
    }
    // Added after `display-graphic`, so a picture in a right-aligned
    // paragraph follows the paragraph rather than centring.
    let align_tags = [gtk::Justification::Center, gtk::Justification::Right].map(|justification| {
        let tag = gtk::TextTag::builder().justification(justification).build();
        table.add(&tag);
        tag
    });
    for tag in syntax_tags.values() {
        table.add(tag);
    }
    let headings: Vec<_> = reader_layout::HEADINGS
        .iter()
        .map(|style| {
            let tag = gtk::TextTag::builder()
                .weight(style.weight)
                .scale(style.scale)
                .line_height(metrics.line_factor(style.leading.unwrap_or(leading)) as f32)
                .build();
            table.add(&tag);
            tag
        })
        .collect();
    let mut flows: Vec<Flow> = Vec::new();
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut links = Vec::new();
    let mut graphics = Vec::new();
    let mut decorations = Vec::new();
    let mut active_callout: Option<(i32, gdk::RGBA, usize, &'static str)> = None;
    let mut callout_titles = Vec::new();
    let mut outline = Vec::new();
    let mut offset = 0_i32;
    if properties {
        // A placeholder line that `ReaderView::mount_properties` turns into the card.
        text.push_str("\u{fffc}\n");
        offset = 2;
        let mut flow = Flow::new(0, 0, em);
        flow.top = Gap::default();
        // `margin: 0 0 1.65em` at the card's max(13px, .86em) font size.
        flow.bottom = Gap::margin(1.65 * (0.86 * em).max(13.0));
        flow.end = offset;
        flows.push(flow);
        ranges.push((widget_line.clone(), 0, offset));
    }
    let mut anchors = Vec::new();
    let mut summaries: Vec<(usize, i32)> = Vec::new();
    let mut summary_links: Vec<(String, i32, i32)> = Vec::new();
    let mut rows = blocks.iter().enumerate().peekable();
    // `<details>` sections: how many met so far, and the end of a hidden body.
    let mut details_seen = 0usize;
    let mut hidden_until = 0usize;
    // Foldable callouts (`[!kind]-`/`[!kind]+`), numbered apart from `<details>`.
    let mut code_seen = 0;
    let mut callouts_seen = 0usize;
    // Their title blocks, with the chevron (and folded to the title), made
    // first: links borrow from the runs until the end.
    let folded_titles: std::collections::HashMap<usize, Vec<smd_document::Run>> = blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| Some((index, block.callout_start.as_ref().and(block.callout_fold)?)))
        .enumerate()
        .map(|(number, (index, initial))| {
            let open = initial != toggled.contains(&(CALLOUT_FOLDS + number));
            (index, fold_callout_title(&blocks[index].runs, open))
        })
        .collect();
    while let Some((index, block)) = rows.next() {
        let details = block.details.map(|details| {
            details_seen += 1;
            (details_seen - 1, details.open != toggled.contains(&(details_seen - 1)), details.body)
        });
        // Keep disclosure IDs stable when an enclosing section is hidden.
        if block.kind == BlockKind::Code {
            code_seen += 1;
        }
        if block.callout_start.is_some() && block.callout_fold.is_some() {
            callouts_seen += 1;
        }
        if index < hidden_until {
            // Inside a closed section; a callout ending there ends here.
            if block.callout_end {
                if let Some((begin, accent, first, icon)) = active_callout.take() {
                    reader_layout::close_callout(&mut flows, first, em, decorations.len());
                    decorations.push(Decoration {
                        start: begin,
                        end: offset.saturating_sub(1),
                        kind: Kind::Callout(accent, 0.0, 0.0, Some(icon)),
                    });
                }
            }
            continue;
        }
        if let Some((_, false, body)) = details {
            hidden_until = index + 1 + body;
        }
        let start = offset;
        if let Some(source) = block.source_start {
            anchors.push((start, source));
        }
        if let Some(heading) = heading(block, start) {
            outline.push(heading);
        }
        let start_byte = text.len();
        if let Some(kind) = block.callout_start.as_deref() {
            active_callout = Some((start, decorations::callout_color(kind), flows.len(), decorations::callout_icon(kind)));
        }
        // A foldable callout: its title toggles it; folded, only the title
        // shows and the callout's other blocks are skipped (as `<details>`).
        let callout_fold = block.callout_start.as_ref().and(block.callout_fold).map(|initial| {
            let number = CALLOUT_FOLDS + callouts_seen - 1;
            let open = initial != toggled.contains(&number);
            if !open && !block.callout_end {
                let last = blocks[index..].iter().position(|next| next.callout_end).map_or(blocks.len() - 1, |at| index + at);
                hidden_until = last + 1;
            }
            (number, open)
        });
        let mut flow = Flow::new(start, block.list_depth, em);
        if block.kind == BlockKind::TableRow && block.table_header {
            let end = blocks[index + 1..]
                .iter()
                .take_while(|next| next.kind == BlockKind::TableRow && !next.table_header)
                .count()
                + index
                + 1;
            let model = table::Model::from_blocks(&blocks[index..end]);
            let (row_count, column_count) = model.logical_size();
            if row_count * column_count <= 512 {
                for _ in index + 1..end {
                    rows.next();
                }
                let fallback = model.search_text();
                text.push_str(&fallback);
                offset += fallback.chars().count() as i32;
                graphics.push(GraphicRange {
                    start,
                    end: offset,
                    content: Graphic::Table(model),
                });
                text.push('\n');
                offset += 1;
                ranges.push((widget_line.clone(), start, offset));
                if block.quote_depth > 0 {
                    ranges.push(((quote).clone(), start, offset));
                }
                flow.top = Gap::margin(1.4 * em);
                flow.bottom = Gap::margin(1.4 * em);
                flow.end = offset;
                flows.push(flow);
                if blocks[end - 1].callout_end {
                    if let Some((begin, accent, first, icon)) = active_callout.take() {
                        reader_layout::close_callout(&mut flows, first, em, decorations.len());
                        decorations.push(Decoration {
                            start: begin,
                            end: offset - 1,
                            kind: Kind::Callout(accent, 0.0, 0.0, Some(icon)),
                        });
                    }
                }
                continue;
            }
        }
        let language = block.language.to_ascii_lowercase();
        let visual = block.kind == BlockKind::Code && smd_document::visual::is_visual(&language);
        let rendered = if visual {
            let body: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            smd_document::visual::svg(&language, &body)
        } else { None };
        let svg = rendered.is_some() || (block.kind == BlockKind::Code && language == "svg");
        let mermaid =
            block.kind == BlockKind::Code && block.language.eq_ignore_ascii_case("mermaid");
        let step_source: Option<String> = (block.kind == BlockKind::Code
            && matches!(language.as_str(), "smd-steps" | "smd-step-grid"))
        .then(|| block.runs.iter().map(|run| run.text.as_str()).collect::<String>())
        .filter(|source| step_cards::valid(source));
        let steps = step_source.is_some();
        if let Some(source) = step_source {
            // `ReaderView::mount_steps` mounts the deck at this placeholder.
            text.push_str("\u{fffc}\n");
            offset += 2;
            ranges.push((widget_line.clone(), start, offset));
            code_headers.push(CodeHeader {
                number: code_seen,
                offset: start,
                end: offset,
                language: "smd-steps".to_owned(),
                source,
                output: None,
            });
            flow.top = Gap::margin(1.45 * em);
            flow.bottom = Gap::margin(1.45 * em);
        } else if svg || mermaid {
            let source = rendered.unwrap_or_else(|| block.runs.iter().map(|run| run.text.as_str()).collect());
            let label = if svg {
                "SVG diagram"
            } else {
                "Mermaid diagram"
            };
            text.push_str(label);
            offset += label.len() as i32;
            graphics.push(GraphicRange {
                start,
                end: offset,
                content: if svg {
                    Graphic::Svg(source)
                } else {
                    Graphic::Mermaid(source)
                },
            });
            text.push('\n');
            offset += 1;
            ranges.push(((display_math).clone(), start, offset));
            flow.top = Gap::margin(1.5 * em);
            flow.bottom = Gap::margin(1.5 * em);
        } else if block.kind == BlockKind::Rule {
            text.push('\u{200b}');
            offset += 1;
            decorations.push(Decoration {
                start,
                end: start,
                kind: Kind::Rule,
            });
            flow.top = Gap::margin(0.5 * em);
            flow.bottom = Gap::margin(0.5 * em);
        } else {
            if block.kind == BlockKind::Code {
                // The disclosure summary; `ReaderView::mount_code` mounts it.
                text.push_str("\u{fffc}\n");
                offset += 2;
                ranges.push((widget_line.clone(), start, offset));
                ranges.push((code_header.clone(), start, offset));
                flow.inner.push((offset, Gap { fixed: 17.0, margin: 0.0 }));
            }
            if let Some((number, open, _)) = details {
                text.push(if open { '▾' } else { '▸' });
                text.push('\u{2002}');
                ranges.push((chevron_tag.clone(), offset, offset + 1));
                offset += 2;
                summaries.push((number, start));
            }
            let runs = folded_titles.get(&index).unwrap_or(&block.runs);
            for (position, run) in runs.iter().enumerate() {
                let display = matches!(run.kind, RunKind::DisplayMath | RunKind::Image);
                if display && !text.ends_with('\n') {
                    text.push('\n');
                    offset += 1;
                }
                let start = offset;
                if display && start > flow.start {
                    flow.inner.push((start, metrics.display_gap()));
                }
                if run.kind == RunKind::Image && run.text.is_empty() {
                    text.push_str("[Image]");
                    offset += 7;
                } else if position == 0 && block.list_depth > 0 && run.text.starts_with("• ") {
                    // Chromium's outside disc sits further from the text.
                    text.push(reader_layout::bullet(block.list_depth));
                    text.push('\u{2002}');
                    ranges.push((bullet_tag.clone(), start, start + 1));
                    if reader_layout::bullet(block.list_depth) != '•' {
                        ranges.push((hollow_tag.clone(), start, start + 1));
                    }
                    text.push_str(&run.text["• ".len()..]);
                    offset += run.text.chars().count() as i32;
                } else if let Some((at, checked)) =
                    reader_layout::task_at(&run.text).filter(|_| position == 0 && block.list_depth > 0)
                {
                    // A task's box hangs in the bullet's place (or after an
                    // ordered item's number), with the bullet's en space
                    // before the text.
                    let (number, task) = run.text.split_at(at);
                    let (task, rest) = task.split_at("☐ ".len());
                    text.push_str(number);
                    text.push_str(task.trim_end());
                    text.push('\u{2002}');
                    text.push_str(rest);
                    offset += run.text.chars().count() as i32;
                    let glyph = start + number.chars().count() as i32;
                    ranges.push((task_glyph.clone(), glyph, glyph + 1));
                    decorations.push(Decoration { start: glyph, end: glyph + 1, kind: Kind::Task(checked) });
                } else if run.kind == RunKind::Code && block.kind != BlockKind::Code && !run.text.is_empty() {
                    text.push('\u{a0}');
                    text.push_str(&run.text);
                    text.push('\u{a0}');
                    offset += run.text.chars().count() as i32 + 2;
                    ranges.push((code_pad.clone(), start, start + 1));
                    ranges.push((code_pad.clone(), offset - 1, offset));
                } else {
                    text.push_str(&run.text);
                    if !matches!(run.kind, RunKind::Math | RunKind::DisplayMath | RunKind::Code) {
                        for (index, character) in run.text.chars().enumerate() {
                            if matches!(character, '\u{2014}' | '\u{2013}') && (index > 0 || start > 0) {
                                let at = offset + index as i32;
                                ranges.push((dash_glue.clone(), at - 1, at + 1));
                            }
                        }
                    }
                    offset += run.text.chars().count() as i32;
                }
                if matches!(run.kind, RunKind::Math | RunKind::DisplayMath)
                    && run.text.len() <= 8192
                {
                    graphics.push(GraphicRange {
                        start,
                        end: offset,
                        content: Graphic::Formula(
                            MathSnippet {
                                tex: run.text.clone(),
                                display,
                            },
                            run.source_syntax
                                .clone()
                                .unwrap_or_else(|| run.text.clone()),
                        ),
                    });
                }
                // `\tag{…}`: the equation's number beside it, as MathJax.
                if let Some(number) = run.tag.as_deref().filter(|_| run.kind == RunKind::DisplayMath) {
                    text.push_str("\u{2003}\u{2003}");
                    text.push_str(number);
                    offset += 2 + number.chars().count() as i32;
                }
                if run.kind == RunKind::Image {
                    if let Some(target) = run.target.as_ref() {
                        let size = block.image_size(position).map(|size| (size.width, size.height));
                        graphics.push(GraphicRange {
                            start,
                            end: offset,
                            content: Graphic::Picture(target.clone(), run.text.clone(), size),
                        });
                    }
                }
                if display {
                    text.push('\n');
                    offset += 1;
                    ranges.push(((display_math).clone(), start, offset));
                    if position == 0 {
                        flow.top = metrics.display_gap();
                    }
                    if position + 1 == runs.len() {
                        flow.bottom = metrics.display_gap();
                    } else {
                        flow.inner.push((offset, metrics.display_gap()));
                    }
                }
                if run.marks & BOLD != 0 {
                    ranges.push(((bold).clone(), start, offset));
                }
                if run.marks & ITALIC != 0 {
                    ranges.push(((italic).clone(), start, offset));
                }
                if run.marks & STRIKE != 0 {
                    ranges.push(((strike).clone(), start, offset));
                }
                if run.marks & smd_document::SUB != 0 {
                    ranges.push((sub_tag.clone(), start, offset));
                } else if run.marks & smd_document::SUP != 0 {
                    ranges.push((sup_tag.clone(), start, offset));
                }
                if run.kind != RunKind::Text && run.kind != RunKind::Image {
                    ranges.push((
                        if block.kind == BlockKind::Code {
                            code_block.clone()
                        } else if run.kind == RunKind::Code {
                            code.clone()
                        } else {
                            math_source.clone()
                        },
                        start,
                        offset,
                    ));
                }
                if run.kind != RunKind::Image {
                    if let Some(target) = run.target.as_deref() {
                        links.push((target, start, offset));
                    }
                } else if let Some(link) = run.link.as_deref() {
                    links.push((link, start, offset));
                }
            }
        }
        if !text.ends_with('\n') {
            text.push('\n');
            offset += 1;
        }
        // A Python cell's output area, mounted inside its code box and empty
        // (a hairline) until the cell runs.
        let cell_output = (block.kind == BlockKind::Code
            && !svg
            && !mermaid
            && !steps
            && matches!(block.language.to_ascii_lowercase().as_str(), "python" | "py"))
        .then(|| {
            let at = offset;
            text.push_str("\u{fffc}\n");
            offset += 2;
            ranges.push((cell_slot.clone(), at, offset));
            at
        });
        flow.end = offset;
        if matches!(block.kind, BlockKind::Paragraph | BlockKind::Heading) {
            match block.align {
                smd_document::Align::Center => ranges.push((align_tags[0].clone(), start, offset)),
                smd_document::Align::End => ranges.push((align_tags[1].clone(), start, offset)),
                smd_document::Align::Start => {}
            }
        }
        if let Some(&(number, summary)) = summaries.last().filter(|(_, at)| *at == start) {
            ranges.push((summary_tag.clone(), summary, offset - 1));
            summary_links.push((format!("{DETAILS_LINK}{number}"), summary, offset - 1));
        }
        if block.kind == BlockKind::Heading {
            let level = usize::from(block.level.clamp(1, 6) - 1);
            ranges.push(((headings[level]).clone(), start, offset));
            let style = &reader_layout::HEADINGS[level];
            let size = style.scale * em;
            flow.top = Gap::margin(style.above * size);
            flow.bottom = Gap {
                fixed: if block.level == 2 { 0.36 * size + 1.0 } else { 0.0 },
                margin: style.below * size,
            };
            if block.level == 2 {
                decorations.push(Decoration {
                    start,
                    end: offset.saturating_sub(1),
                    kind: Kind::HeadingRule(0.36 * size as f32),
                });
            }
        } else if block.kind == BlockKind::Rule {
            ranges.push(((rule_line).clone(), start, offset));
        } else if block.kind == BlockKind::Code && !svg && !mermaid && !steps {
            flow.code_box(em, decorations.len());
            let source: String = block.runs.iter().map(|run| run.text.as_str()).collect();
            // The body follows the "\u{fffc}\n" summary line.
            if source.len() <= 200_000 {
                for (from, to, kind) in syntax::spans(&block.language, &source) {
                    if let Some(tag) = syntax_tags.get(&kind) {
                        ranges.push((tag.clone(), start + 2 + from as i32, start + 2 + to as i32));
                    }
                }
            }
            code_headers.push(CodeHeader {
                number: code_seen,
                offset: start,
                end: offset,
                language: if visual || language == "smd-step-grid" {
                    format!("{} ⚠", block.language)
                } else {
                    block.language.clone()
                },
                source: source.trim_end_matches('\n').to_owned(),
                output: cell_output,
            });
            decorations.push(Decoration {
                start,
                end: offset.saturating_sub(1),
                kind: Kind::Code(0.0, 0.0),
            });
        } else if block.list_depth > 0 {
            if let Some(marker) = reader_layout::list_marker(block) {
                if block.runs.first().and_then(|run| reader_layout::task_at(&run.text)).is_some_and(|(_, done)| done) {
                    ranges.push((task_done.clone(), start, offset));
                }
                let tag = metrics.list_tag(&table, block.list_depth, &marker);
                // Only the marker's line hangs; lines after display maths
                // or images inside the item align with the item's text.
                let first_end = start
                    + text[start_byte..]
                        .split('\n')
                        .next()
                        .unwrap_or("")
                        .chars()
                        .count() as i32;
                if first_end + 1 < offset {
                    ranges.push((tag, start, first_end + 1));
                    let rest = metrics.list_continuation_tag(&table, block.list_depth);
                    ranges.push((rest, first_end + 1, offset));
                } else {
                    ranges.push((tag, start, offset));
                }
            }
        }
        if block.quote_depth > 0 {
            ranges.push(((quote).clone(), start, offset));
        }
        if let Some((begin, accent, first, icon)) = active_callout {
            if begin == start {
                let end = start
                    + text[start_byte..]
                        .split('\n')
                        .next()
                        .unwrap_or("")
                        .chars()
                        .count() as i32;
                callout_titles.push((start, end, accent));
                if let Some((number, _)) = callout_fold {
                    summary_links.push((format!("{DETAILS_LINK}{number}"), start, end));
                }
                ranges.push((callout_title.clone(), start, end));
                ranges.push((callout_title_indent.clone(), start, end));
                flow.top = Gap::margin(0.25 * 0.89 * em);
                if end + 1 < offset {
                    flow.inner.insert(0, (end + 1, Gap::margin(0.55 * 0.89 * em).max(0.4 * em)));
                    // The first paragraph shares the title's block, so it
                    // takes `.callout > p`'s bottom margin here.
                    if block.kind == BlockKind::Paragraph && block.list_depth == 0 {
                        flow.bottom = Gap::margin(0.45 * em);
                    }
                }
            } else if block.kind == BlockKind::Paragraph && block.list_depth == 0 {
                flow.top = Gap::margin(0.4 * em);
                flow.bottom = Gap::margin(0.45 * em);
            }
            flows.push(flow);
            if block.callout_end {
                reader_layout::close_callout(&mut flows, first, em, decorations.len());
                decorations.push(Decoration {
                    start: begin,
                    end: offset.saturating_sub(1),
                    kind: Kind::Callout(accent, 0.0, 0.0, Some(icon)),
                });
                active_callout = None;
            }
            continue;
        }
        flows.push(flow);
    }
    buffer.set_text(&text);
    buffer.apply_tag(&body, &buffer.start_iter(), &buffer.end_iter());
    for (tag, start, end) in ranges {
        buffer.apply_tag(
            &tag,
            &buffer.iter_at_offset(start),
            &buffer.iter_at_offset(end),
        );
    }
    for (href, start, end) in summary_links {
        links::tag_range(&buffer, &buffer.iter_at_offset(start), &buffer.iter_at_offset(end), &href);
    }
    for (href, start, end) in links {
        links::tag_range(
            &buffer,
            &buffer.iter_at_offset(start),
            &buffer.iter_at_offset(end),
            href,
        );
    }
    for (start, end, color) in callout_titles {
        let tag = gtk::TextTag::builder().foreground_rgba(&color).build();
        table.add(&tag);
        buffer.apply_tag(
            &tag,
            &buffer.iter_at_offset(start),
            &buffer.iter_at_offset(end),
        );
    }
    reader_layout::apply(&buffer, &flows, &mut decorations, separated);
    decorations.sort_by_key(|band| band.start);
    (buffer, graphics, decorations, outline, code_headers, anchors)
}

// Resolve against the complete note, including content omitted by the reader.
fn reference_target(blocks: &[smd_document::Block], text: &str, fragment: &str) -> Option<(usize, usize)> {
    if let Some(id) = fragment.strip_prefix('^') {
        let offset = smd_document::editing::block_offset(text, id)?;
        let byte = text.char_indices().nth(offset).map_or(text.len(), |(byte, _)| byte);
        let index = blocks.iter().rposition(|b| b.source_start.is_some_and(|at| at <= byte))?;
        return Some((index, byte));
    }
    let mut counts = std::collections::HashMap::new();
    let slug = outline::heading_slug(fragment);
    let mut matched = None;
    for (index, block) in blocks.iter().enumerate() {
        if block.runs.iter().any(|r| r.anchors.iter().any(|id| id == fragment)) {
            return Some((index, block.source_start?));
        }
        if let Some(h) = heading(block, 0) {
            let id = outline::heading_id(&h.title, &mut counts);
            if id == fragment {
                return Some((index, block.source_start.unwrap_or(h.source)));
            }
            if id == slug {
                matched = Some((index, block.source_start.unwrap_or(h.source)));
            }
        }
    }
    matched
}

fn reveal_sections(blocks: &[smd_document::Block], target: usize, toggled: &mut std::collections::HashSet<usize>) -> bool {
    let mut changed = false;
    let mut details = 0;
    let mut callouts = CALLOUT_FOLDS;
    for (index, block) in blocks.iter().take(target + 1).enumerate() {
        let mut open = |number, initial| {
            changed |= if initial { toggled.remove(&number) } else { toggled.insert(number) };
        };
        if let Some(section) = block.details {
            if index < target && target <= index + section.body {
                open(details, section.open);
            }
            details += 1;
        }
        if let Some(initial) = block.callout_start.as_ref().and(block.callout_fold) {
            if !blocks[index..target].iter().any(|b| b.callout_end) {
                open(callouts, initial);
            }
            callouts += 1;
        }
    }
    changed
}

fn heading(block: &smd_document::Block, preview: i32) -> Option<outline::Heading> {
    Some(outline::Heading {
        level: block.level,
        title: block.runs.iter().map(|run| run.text.as_str()).collect(),
        source: block.heading_source?,
        preview,
    })
}

fn show_error(app: &gtk::Application, title: &str, detail: &str) {
    let parent = app.active_window();
    let root = parent
        .as_ref()
        .and_then(gtk::prelude::GtkWindowExt::child)
        .and_downcast::<gtk::Overlay>();
    if let Some(root) = root {
        chrome::prompt(&root, title, detail, None::<(&str, fn())>);
        return;
    }
    let window = chrome::window(app, title, 590, 320);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&chrome::header(title).handle);
    let root = gtk::Overlay::new();
    root.set_child(Some(&body));
    window.set_child(Some(&root));
    window.present();
    let title = title.to_owned();
    let detail = detail.to_owned();
    root.add_tick_callback(move |root, _| {
        chrome::prompt(root, &title, &detail, None::<(&str, fn())>);
        glib::ControlFlow::Break
    });
}

fn pick_note(parent: &impl IsA<gtk::Window>, open: impl FnOnce(gio::File) + 'static) {
    let chooser = gtk::FileDialog::builder()
        .title(tr("Open note"))
        .modal(true)
        .accept_label(tr("Open"))
        .build();
    chooser.open(
        Some(parent.as_ref()),
        gio::Cancellable::NONE,
        move |result| {
            if let Ok(file) = result {
                open(file);
            }
        },
    );
}

fn show_folder(app: &gtk::Application, folder: gio::File) {
    let title = folder
        .basename()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Reze".into());
    let window = chrome::window(app, &title, 600, 640);
    let toolbar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let header = chrome::header(&title);
    let choose = chrome::action_button("smd-folder-symbolic", tr("Open folder"));
    choose.add_css_class("header-action");
    header.start.append(&choose);
    toolbar.append(&header.handle);
    let app = app.clone();
    let search_app = app.clone();
    let actions = gio::SimpleActionGroup::new();
    window.insert_action_group("note", Some(&actions));
    let root = gtk::Overlay::new();
    let search_root = root.downgrade();
    toolbar.append(&workspace::sidebar(
        &choose,
        &actions,
        Rc::new(RefCell::new(Some(workspace::Location::new(folder)))),
        move |file, location| {
            tabs::open(&app, &file, Some(location));
        },
        move |location| {
            if let Some(root) = search_root.upgrade() {
                let app = search_app.clone();
                workspace_search::present(
                    &root,
                    location,
                    Vec::new(),
                    move |file, folder, span, text| {
                        if let Some(host) = tabs::open(&app, &file, folder) {
                            host.highlight_search_match(span, text);
                        }
                    },
                );
            }
        },
    ));
    root.set_child(Some(&toolbar));
    window.set_child(Some(&root));
    window.present();
}

/// Finds the picture under a point of the Read or Live view, for the copy
/// button and the right-click menu.
fn media_probe(document: &Rc<DocumentWindow>) -> media_copy::Probe {
    let weak = Rc::downgrade(document);
    Rc::new(move |view: &gtk::TextView, x: f64, y: f64| {
        let document = weak.upgrade()?;
        let iter = links::iter_at(view, x, y)?;
        let paintable = iter.paintable()?;
        let (source, look) = if view == &document.preview {
            document.graphics.borrow().as_ref()?.picture_media(&paintable)?
        } else {
            document.projection.get()?.media_for(&paintable)?
        };
        Some(media_copy::Media { source, look, area: view.iter_location(&iter) })
    })
}

/// Finds the code block or formula under a point of the editor, from the
/// note's source: through the Live projection, or directly in Source.
fn block_probe(document: &Rc<DocumentWindow>) -> context_menu::BlockProbe {
    let weak = Rc::downgrade(document);
    Rc::new(move |view: &gtk::TextView, iter: &gtk::TextIter| {
        let document = weak.upgrade()?;
        let offset = match document.projection.get() {
            Some(projection) if projection.shows(&view.buffer()) => projection.to_source(iter.offset()),
            _ => iter.offset(),
        };
        smd_document::copyable_at(&document.text(), offset)
    })
}

/// Text views nested in `widget` (table cells, code boxes), depth first.
fn text_views_within(widget: &gtk::Widget) -> Vec<gtk::TextView> {
    let mut found = Vec::new();
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(view) = current.downcast_ref::<gtk::TextView>() {
            found.push(view.clone());
        }
        found.extend(text_views_within(&current));
        child = current.next_sibling();
    }
    found
}

/// Packaged installs (they carry an `install-kind` file beside the app)
/// use the release ID their desktop entry names; development and preview
/// builds keep their own, so both can run side by side.
fn application_id() -> &'static str {
    let packaged = app_dirs::installed("install-kind").is_some_and(|kind| kind.is_file());
    if packaged {
        "dev.agichaos.Reze"
    } else {
        "dev.agichaos.RezePreview"
    }
}

fn main() -> glib::ExitCode {
    // Super MD's settings folders become Reze's before anything reads them.
    app_dirs::migrate();
    memory::tune_allocator();
    memory::skip_software_vulkan();
    memory::single_gpu_stack();
    memory::name_process();
    let app = gtk::Application::builder()
        .application_id(application_id())
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_startup(|app| {
        memory::start_reports();
        i18n::init();
        shortcuts::apply(app);
        if let Some(display) = gdk::Display::default() {
            chrome::load_icons(&display);
            fonts::register_bundled();
            appearance::Skin::install(&display);
            appearance::apply_motion();
            settings::apply_accessibility();
        }
        if agent_bridge::enabled_setting() {
            if let Err(error) = agent_bridge::set_enabled(true) {
                eprintln!("Live Agent Access could not start: {error}");
            }
        }
        agent_clients::sync_installed_skills();
        session::debug_positions();
    });
    app.connect_shutdown(|_| {
        python_group::shutdown();
        cloud_mcp::stop();
        agent_bridge::stop();
    });
    app.connect_open(|app, files, _| {
        // Start-up leaves ~35 MB of freed heap behind (parsing, the first
        // layout): hand it back once the first window has settled.
        memory::trim_soon();
        // A first launch with files still brings the previous tabs back.
        if app.active_window().is_none() {
            session::restore(app);
        }
        for file in files {
            if file.query_file_type(gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
                == gio::FileType::Directory
            {
                show_folder(app, file.clone());
            } else {
                tabs::open(app, file, None);
            }
        }
    });
    let new_window = gio::SimpleAction::new("new-window", None);
    let target = app.downgrade();
    new_window.connect_activate(move |_, _| {
        if let Some(app) = target.upgrade() {
            tabs::open_untitled_window(&app);
        }
    });
    app.add_action(&new_window);
    let typewriter = gio::SimpleAction::new("typewriter", None);
    typewriter.connect_activate(|_, _| source_chrome::set_typewriter(!source_chrome::typewriter()));
    app.add_action(&typewriter);
    app.connect_activate(|app| {
        // Start-up leaves ~35 MB of freed heap behind (parsing, the first
        // layout): hand it back once the first window has settled.
        memory::trim_soon();
        if let Some(window) = app.active_window() {
            window.present();
        } else if !session::restore(app) {
            // As Qt: the previous tabs, else a blank Untitled note.
            tabs::open_untitled_window(app);
        }
    });
    app.run()
}

/// Byte ranges of `![…](target)` image links whose destination is `target`,
/// in source order.
fn image_link_ranges(text: &str, target: &str) -> Vec<(usize, usize)> {
    use std::sync::OnceLock;
    static LINK: OnceLock<regex::Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| {
        regex::Regex::new(r#"!\[(?:[^\]\\]|\\.)*\]\(\s*(<[^>]*>|[^\s)]+)(?:\s+"[^"]*")?\s*\)"#)
            .expect("image link pattern")
    });
    let wanted = target.trim().trim_start_matches('<').trim_end_matches('>');
    link.captures_iter(text)
        .filter(|found| {
            let destination = found[1].trim_start_matches('<').trim_end_matches('>');
            destination == wanted
        })
        .filter_map(|found| found.get(0).map(|whole| (whole.start(), whole.end())))
        .collect()
}

/// Shows the study bar while the pointer is in the top 56 px or on the bar,
/// and hides it 2.2 s after the pointer leaves (Qt's `chromeIdle`).
/// The Find bar sits under the fullscreen study bar while that slides in,
/// and moves back up as it leaves: the bar never covers it.
fn clear_of_study(study: &gtk::Revealer, find: &gtk::Box) {
    const GAP: i32 = 12;
    let follow = {
        let find = find.downgrade();
        move |study: &gtk::Revealer| {
            let Some(find) = find.upgrade() else { return };
            let shown = if study.is_visible() { study.height().max(0) } else { 0 };
            if find.margin_top() != GAP + shown {
                find.set_margin_top(GAP + shown);
            }
        }
    };
    let ticking: Rc<Cell<bool>> = Rc::default();
    let start = {
        let follow = follow.clone();
        move |study: &gtk::Revealer| {
            follow(study);
            if ticking.replace(true) {
                return;
            }
            let (follow, ticking) = (follow.clone(), ticking.clone());
            // Follow the slide frame by frame; stop once it has settled.
            study.add_tick_callback(move |widget, _| {
                let study = widget.downcast_ref::<gtk::Revealer>().expect("revealer");
                follow(study);
                if study.reveals_child() == study.is_child_revealed() {
                    ticking.set(false);
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }
    };
    let on_reveal = start.clone();
    study.connect_reveal_child_notify(move |study| on_reveal(study));
    study.connect_child_revealed_notify(move |study| start(study));
    study.connect_visible_notify(move |study| follow(study));
}

fn study_reveal(surface: &gtk::Overlay, study: &gtk::Revealer, bar: &gtk::Box) {
    let idle: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (target, over) = (study.downgrade(), bar.downgrade());
    motion.connect_motion(move |_, _, y| {
        let Some(study) = target.upgrade().filter(|study| study.is_visible()) else { return };
        if y < 56.0 {
            study.set_reveal_child(true);
        }
        if !study.reveals_child() {
            return;
        }
        if let Some(timer) = idle.take() {
            timer.remove();
        }
        let (target, over, slot) = (study.downgrade(), over.clone(), idle.clone());
        idle.replace(Some(glib::timeout_add_local_once(std::time::Duration::from_millis(2200), move || {
            slot.take();
            let hovered = over.upgrade().is_some_and(|bar| bar.state_flags().contains(gtk::StateFlags::PRELIGHT) || bar.focus_child().is_some());
            if let Some(study) = target.upgrade().filter(|_| !hovered) {
                study.set_reveal_child(false);
            }
        })));
    });
    surface.add_controller(motion);
}

#[cfg(test)]
mod html_read_tests {
    use super::*;

    fn tagged(buffer: &gtk::TextBuffer, at: i32, check: impl Fn(&gtk::TextTag) -> bool) -> bool {
        buffer.iter_at_offset(at).tags().iter().any(check)
    }

    #[gtk::test]
    fn visual_fences_in_read_and_live() {
        let note = r#"# Visual study notes

```reze-tree
{"values":["8","4","12"]}
```

```reze-chart
{"title":"Quadratic","series":[{"expression":"x^2"}]}
```

```smd-diagram
{"width":300,"height":140,"nodes":[{"id":"a","label":"Start","x":150,"y":70}],"edges":[]}
```

```reze-step-grid
{"title":"Steps","steps":[{"label":"One","markdown":"First"},{"label":"Two","markdown":"Last"}]}
```
"#;
        let blocks = smd_document::rich_presentation_html(note);
        let (buffer, graphics, _, _, headers, _) = preview_buffer(&blocks, 18.0, false, false);
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        assert!(!text.contains('{'), "{text}");
        assert_eq!(graphics.len(), 3);
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].language, "smd-steps");
        let elements = smd_document::live_elements_html(note);
        assert_eq!(elements.len(), 4);
        for ((range, element), graphic) in elements.iter().zip(&graphics) {
            assert_eq!(note.chars().nth(range.start as usize), Some('`'));
            let smd_document::LiveElement::Diagram { source, mermaid: false } = element else { panic!() };
            let Graphic::Svg(svg) = &graphic.content else { panic!() };
            assert_eq!(source.as_ref(), svg);
        }
        assert!(matches!(elements[3].1, smd_document::LiveElement::Steps(_)));
    }

    #[gtk::test]
    fn invalid_visual_keeps_the_source_and_warns() {
        let note = "```reze-chart\n{bad}\n```";
        let blocks = smd_document::rich_presentation_html(note);
        let (_, graphics, _, _, headers, _) = preview_buffer(&blocks, 18.0, false, false);
        assert!(graphics.is_empty());
        assert_eq!(headers[0].source, "{bad}");
        assert!(headers[0].language.contains('⚠'));
        assert!(smd_document::live_elements_html(note).is_empty());
    }

    #[gtk::test]
    fn references_expand_only_their_enclosing_sections() {
        let note = "é\n\n<details><summary>First</summary>\n\nOutside\n\n</details>\n\n<details><summary>Second</summary>\n\n> [!tip]- Hint\n>\n> ## Destination\n>\n> Body\n\n</details>\n";
        let blocks = smd_document::rich_presentation_html(note);
        let (index, _) = reference_target(&blocks, note, "destination").unwrap();
        let mut toggles = std::collections::HashSet::new();
        assert!(reveal_sections(&blocks, index, &mut toggles));
        assert_eq!(toggles, [1, CALLOUT_FOLDS].into_iter().collect());
        assert!(!reveal_sections(&blocks, index, &mut toggles));
        let (buffer, ..) = preview_buffer_with(&blocks, 18.0, false, false, &toggles);
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        assert!(text.contains("Destination") && !text.contains("Outside"));
    }

    #[gtk::test]
    fn footnote_reference_targets_the_definition() {
        let note = "See [^Case] and [^case].\n\n[^case]: Definition";
        let blocks = smd_document::rich_presentation_html(note);
        let target = blocks[0].runs.iter().filter_map(|r| r.target.as_deref()).collect::<Vec<_>>();
        assert_eq!(target.len(), 2);
        assert_eq!(target[0], target[1]);
        let anchor = target[0].strip_prefix('#').unwrap();
        assert!(blocks.iter().skip(1).flat_map(|b| &b.runs).any(|run| run.anchors.iter().any(|id| id == anchor)));
    }

    #[gtk::test]
    fn readme_html_renders_without_tag_text() {
        // The top of Reze's README (2026-12-10).
        let top = r##"<p align="center">
  <img src="docs/assets/reze-logo.svg" width="112" height="112" alt="Reze logo">
</p>

<h1 align="center">Reze</h1>

<p align="center">
  Beautiful, fast native Markdown notes for LaTeX, diagrams and step-by-step explanations.<br>
  Material 3 Expressive design on every system, no web engine underneath. Free and open source.<br>
  <sub>Reze was previously named Super MD.</sub>
</p>

<p align="center">
  <a href="https://reze.vexlor.dev">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="#benchmarks-vs-obsidian">Benchmarks</a> ·
  <a href="docs/AUTHORING.md">Authoring guide</a> ·
  <a href="#build-and-contribute">Build from source</a> ·
  <a href="LICENSE">MIT License</a>
</p>

"##;
        let blocks = smd_document::rich_presentation_html(top);
        let (buffer, graphics, _, headings, _, _) = preview_buffer(&blocks, 18.0, false, false);
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        assert!(!text.contains('<') && !text.contains("align="), "{text}");
        assert!(text.contains("Reze\n") && text.contains("Website · Install"), "{text}");
        let logo = graphics
            .iter()
            .find_map(|graphic| match &graphic.content {
                Graphic::Picture(target, alt, size) => Some((target.clone(), alt.clone(), *size)),
                _ => None,
            })
            .unwrap();
        assert_eq!(logo, ("docs/assets/reze-logo.svg".into(), "Reze logo".into(), Some((Some(112), Some(112)))));
        assert_eq!(headings.len(), 1);
        let centred = |tag: &gtk::TextTag| tag.is_justification_set() && tag.justification() == gtk::Justification::Center;
        let title = text.find("Reze\n").unwrap() as i32;
        assert!(tagged(&buffer, title, centred));
        let tagline = text[..text.find("Beautiful, fast").unwrap()].chars().count() as i32;
        assert!(tagged(&buffer, tagline, centred));
        let sub = text[..text.find("Reze was previously").unwrap()].chars().count() as i32;
        assert!(tagged(&buffer, sub, |tag| tag.is_rise_set() && tag.rise() < 0));
        let website = text[..text.find("Website").unwrap()].chars().count() as i32;
        assert_eq!(links::href_at(&buffer.iter_at_offset(website)).as_deref(), Some("https://reze.vexlor.dev"));
    }

    #[gtk::test]
    fn details_start_closed_and_open_on_toggle() {
        let note = "<details>\n<summary>More</summary>\n\nHidden body\n\n</details>\n\n<details open><summary>Shown</summary>\n\nVisible body\n\n</details>\n\nAfter\n";
        let blocks = smd_document::rich_presentation_html(note);
        let read = |toggled: &std::collections::HashSet<usize>| {
            let (buffer, ..) = preview_buffer_with(&blocks, 18.0, false, false, toggled);
            (buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string(), buffer)
        };
        let (text, buffer) = read(&Default::default());
        assert!(text.contains("▸\u{2002}More") && !text.contains("Hidden body"), "{text}");
        assert!(text.contains("▾\u{2002}Shown") && text.contains("Visible body") && text.contains("After"), "{text}");
        let more = text[..text.find("More").unwrap()].chars().count() as i32;
        assert_eq!(links::href_at(&buffer.iter_at_offset(more)).as_deref(), Some("reze-details:0"));
        let (text, _) = read(&[0, 1].into_iter().collect());
        assert!(text.contains("▾\u{2002}More") && text.contains("Hidden body"), "{text}");
        assert!(text.contains("▸\u{2002}Shown") && !text.contains("Visible body") && text.contains("After"), "{text}");
    }

    #[gtk::test]
    fn a_note_changed_on_disk_reloads_unless_edited() {
        // Clean: reloads silently. Dirty: the conflict banner, until
        // "Keep mine" or "Reload from disk"; a newer change raises it again.
        let app = gtk::Application::builder()
            .application_id("dev.supermd.DiskTest")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), "First version\n").unwrap();
        let host = crate::tabs::open(&app, &gio::File::for_path(file.path()), None).unwrap();
        let note = host.active_document();
        let wait = || std::thread::sleep(std::time::Duration::from_millis(1100));
        wait();
        std::fs::write(file.path(), "Second version, from another program\n").unwrap();
        note.check_disk();
        assert_eq!(note.text().as_str(), "Second version, from another program\n");
        assert!(!note.is_dirty());
        note.source.set_text("My unsaved edit\n");
        wait();
        std::fs::write(file.path(), "Third version\n").unwrap();
        note.check_disk();
        assert_eq!(note.text().as_str(), "My unsaved edit\n");
        assert!(note.conflicted() && note.conflict_bar.reveals_child());
        // Autosave waits; an explicit save is refused rather than failing.
        assert!(note.autosave.borrow().is_none());
        // Keep mine: the next save may overwrite the version seen.
        let seen = note.conflict.borrow().clone();
        note.keep_mine();
        assert!(!note.conflicted() && !note.conflict_bar.reveals_child());
        assert_eq!(*note.etag.borrow(), seen);
        assert_eq!(note.text().as_str(), "My unsaved edit\n");
        if let Some(pending) = note.autosave.take() {
            pending.remove();
        }
        // Changed again: the banner comes back.
        wait();
        std::fs::write(file.path(), "Fourth version\n").unwrap();
        note.check_disk();
        assert!(note.conflicted());
        // Reload from disk: the file's text, the edits kept in a copy.
        note.reload_from_disk();
        assert_eq!(note.text().as_str(), "Fourth version\n");
        assert!(!note.conflicted() && !note.is_dirty());
        let folder = super::recovered_folder();
        let copies: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(copies, ["My unsaved edit\n"]);
    }

    #[gtk::test]
    fn split_typing_keeps_the_plain_reader_buffer() {
        let app = gtk::Application::builder()
            .application_id("dev.supermd.SplitPlainTest")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let file = tempfile::NamedTempFile::new().unwrap();
        let host = crate::tabs::open(&app, &gio::File::for_path(file.path()), None).unwrap();
        let note = host.active_document();
        note.change_mode(Mode::Split);
        let text = "# Heading\n\n".to_owned() + &"A line of plain text for the reader.\n\n".repeat(4);
        note.source.set_text(&text);
        note.render();
        let original = note.preview.buffer();
        for i in 0..5 {
            note.source.insert(&mut note.source.iter_at_offset(17 + i), "é");
            let text = note.text();
            let blocks = smd_document::rich_presentation_html(&text);
            note.render_split_edit(&text, blocks);
        }
        assert_eq!(note.preview.buffer(), original);
        assert!(original.text(&original.start_iter(), &original.end_iter(), true).contains("A lineééééé"));
        let text = note.text();
        let blocks = smd_document::rich_presentation_html(&text);
        let (fresh, _, _, _, _, anchors) = preview_buffer(&blocks, note.reading_size(), false, false);
        assert_eq!(note.anchors(), char_anchors(&text, anchors));
        let content = |buf: &gtk::TextBuffer| buf.text(&buf.start_iter(), &buf.end_iter(), true);
        assert_eq!(content(&original), content(&fresh));
        let styled = "Here is **bold text**.";
        note.source.set_text(styled);
        note.render_split_edit(styled, smd_document::rich_presentation_html(styled));
        assert_ne!(note.preview.buffer(), original);
        assert_eq!(content(&note.preview.buffer()).trim(), "Here is bold text.");
    }

    #[gtk::test]
    fn split_ignores_obsolete_or_already_rendered_revisions() {
        let app = gtk::Application::builder()
            .application_id("dev.supermd.SplitTest")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let file = tempfile::NamedTempFile::new().unwrap();
        let host = crate::tabs::open(&app, &gio::File::for_path(file.path()), None).unwrap();
        let note = host.active_document();
        note.change_mode(Mode::Split);
        note.source.set_text("old");
        let old = note.revision.get();
        assert!(note.needs_split_render(old));
        note.source.set_text("new");
        assert!(!note.needs_split_render(old));
        let current = note.revision.get();
        assert!(note.needs_split_render(current));
        note.render();
        assert!(!note.needs_split_render(current));
        note.change_mode(Mode::Source);
        note.source.set_text("newer");
        assert!(!note.needs_split_render(note.revision.get()));
    }

    #[gtk::test]
    fn tagged_equations_show_their_number_and_refs_link() {
        let note = "See \\eqref{euler}.\n\n$$\ne^{i\\pi}+1=0 \\tag{1} \\label{euler}\n$$\n";
        let blocks = smd_document::rich_presentation_html(note);
        let (buffer, ..) = preview_buffer_with(&blocks, 18.0, false, false, &Default::default());
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        assert!(text.starts_with("See (1).") && text.contains("\u{2003}\u{2003}(1)") && !text.contains("\\label"), "{text}");
        assert_eq!(links::href_at(&buffer.iter_at_offset(5)).as_deref(), Some("#eq-euler"));
    }

    #[gtk::test]
    fn task_boxes_keep_their_glyph_and_mute_done_items() {
        use crate::decorations::Kind;
        let blocks = smd_document::rich_presentation_html("- [ ] open\n- [x] done\n\n1. [ ] first\n");
        let (buffer, _, decorations, ..) = preview_buffer(&blocks, 18.0, false, false);
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        assert!(text.contains("☐\u{2002}open") && text.contains("☑\u{2002}done") && text.contains("1. ☐\u{2002}first"), "{text:?}");
        let tasks: Vec<(char, bool)> = decorations
            .iter()
            .filter_map(|band| match band.kind {
                Kind::Task(checked) => Some((buffer.iter_at_offset(band.start).char(), checked)),
                _ => None,
            })
            .collect();
        assert_eq!(tasks, [('☐', false), ('☑', true), ('☐', false)]);
        // The glyph is not drawn (the box is); a done item's text is muted.
        let ink = |at: i32| {
            buffer.iter_at_offset(at).tags().iter().rev().find(|tag| tag.is_foreground_set()).map(|tag| tag.foreground_rgba().unwrap())
        };
        let glyph = text[..text.find('☐').unwrap()].chars().count() as i32;
        assert!(ink(glyph).is_some_and(|rgba| rgba.alpha() < 0.01));
        let done = text[..text.find("done").unwrap()].chars().count() as i32;
        assert_eq!(ink(done), Some(crate::appearance::Skin::role("muted")));
        let open = text[..text.find("open").unwrap()].chars().count() as i32;
        assert_eq!(ink(open), None);
    }

    #[gtk::test]
    fn callouts_fold_as_obsidian() {
        let note = "> [!answer]- Show the answer\n> The answer is 42.\n>\n> More detail.\n\n> [!tip]+ Open tip\n> Tip body.\n\nAfter\n";
        let blocks = smd_document::rich_presentation_html(note);
        let read = |toggled: &std::collections::HashSet<usize>| {
            let (buffer, ..) = preview_buffer_with(&blocks, 18.0, false, false, toggled);
            (buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string(), buffer)
        };
        let (text, buffer) = read(&Default::default());
        assert!(text.contains("Show the answer\u{2002}▸") && !text.contains("42") && !text.contains("More detail"), "{text}");
        assert!(text.contains("Open tip\u{2002}▾") && text.contains("Tip body") && text.contains("After"), "{text}");
        let title = text[..text.find("Show the").unwrap()].chars().count() as i32;
        assert_eq!(links::href_at(&buffer.iter_at_offset(title)).as_deref(), Some(format!("reze-details:{}", super::CALLOUT_FOLDS).as_str()));
        let (text, _) = read(&[super::CALLOUT_FOLDS, super::CALLOUT_FOLDS + 1].into_iter().collect());
        assert!(text.contains("The answer is 42") && text.contains("More detail") && !text.contains("Tip body") && text.contains("After"), "{text}");
    }
}

#[cfg(test)]
mod save_copy_tests {
    use super::{note, save_copy};
    use gtk::gio;
    use smd_portable::PortableDocument;
    use std::{collections::BTreeMap, sync::{Arc, RwLock}};

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8"/></svg>"#;

    fn data() -> String {
        use base64::Engine;
        format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(SVG))
    }

    #[test]
    fn save_as_keeps_a_bundles_pictures() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("note.smd");
        std::fs::write(&source, "x").unwrap();
        let assets = BTreeMap::from([("assets/a.svg".to_string(), Arc::<str>::from(data()))]);
        let format = note::Format::Portable {
            marker: "supermd".into(),
            version: 1,
            compressed: true,
            assets: Arc::new(RwLock::new(assets)),
        };
        let text = "![a](assets/a.svg)\n".to_string();
        // Another bundle: the picture goes with it.
        let copy = folder.path().join("copy.smd");
        save_copy(&gio::File::for_path(&copy), Some(source.clone()), text.clone(), format.clone()).unwrap();
        let packed = PortableDocument::decode_bytes(&std::fs::read(&copy).unwrap()).unwrap();
        assert_eq!(packed.assets.len(), 1, "{:?}", packed.assets.keys());
        assert!(packed.markdown.contains(packed.assets.keys().next().unwrap().as_str()));
        // Markdown: the picture is written beside it.
        let out = tempfile::tempdir().unwrap();
        let markdown = out.path().join("copy.md");
        save_copy(&gio::File::for_path(&markdown), Some(source), text, format).unwrap();
        let written = std::fs::read_to_string(&markdown).unwrap();
        let link = written.split_once("](").unwrap().1.split_once(')').unwrap().0.trim_matches(['<', '>']);
        assert!(out.path().join(link).is_file(), "{written}");
    }

    #[test]
    fn save_as_bundles_a_markdown_notes_linked_pictures() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("note.md");
        std::fs::write(folder.path().join("pic.svg"), SVG).unwrap();
        std::fs::write(&source, "![p](pic.svg)\n").unwrap();
        let copy = folder.path().join("copy.smd");
        let format = note::Format::Markdown { utf8_bom: false };
        save_copy(&gio::File::for_path(&copy), Some(source), "![p](pic.svg)\n".into(), format).unwrap();
        let packed = PortableDocument::decode_bytes(&std::fs::read(&copy).unwrap()).unwrap();
        assert_eq!(packed.assets.len(), 1);
    }
}
