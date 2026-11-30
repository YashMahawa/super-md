mod appearance;
mod assets;
mod bundle;
mod chrome;
mod decorations;
mod diagram_viewer;
mod exports;
mod find;
mod fonts;
mod formula_job;
mod formula_texture;
mod graphics;
mod links;
mod live;
mod live_projection;
mod mode_switcher;
mod motion;
mod note;
mod outline;
mod recent;
mod tab_placement;
mod table;
mod tabs;
mod workspace;
mod workspace_search;
mod zoom;
mod zoom_surface;

use graphics::{Graphic, GraphicRange, GraphicsPreview};
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use smd_document::{BlockKind, MathSnippet, RunKind, BOLD, ITALIC, STRIKE};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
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
    exporting: Cell<bool>,
    export_dialog_open: Cell<bool>,
    mode: Cell<Mode>,
    revision: Cell<u64>,
    rendered_revision: Cell<Option<u64>>,
    outline_revision: Cell<Option<u64>>,
    preview_refresh: RefCell<Option<glib::SourceId>>,
    font_refresh: RefCell<Option<glib::SourceId>>,
    font_anchor: Cell<Option<(i32, f64)>>,
    zoom: zoom::Zoom,
    editor: gtk::TextView,
    source: gtk::TextBuffer,
    live: Rc<live::LiveEditor>,
    projection: Rc<OnceCell<Rc<live_projection::Projection>>>,
    preview: gtk::TextView,
    graphics: RefCell<Option<Rc<GraphicsPreview>>>,
    body: gtk::Paned,
    source_viewport: zoom_surface::Surface,
    read_viewport: zoom_surface::Surface,
    read_pane: gtk::ScrolledWindow,
    toolbar: gtk::Box,
    exit_study: gtk::Button,
    outline: Rc<outline::Outline>,
    folders: gtk::ToggleButton,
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
        let (text, etag, format) = note::Format::open(file)?;
        let editor = text_view(true);
        let source = editor.buffer();
        source.set_enable_undo(false);
        source.set_text(&text);
        source.set_enable_undo(true);
        let live = live::LiveEditor::attach(source.clone(), &editor);
        let projection = Rc::new(OnceCell::<Rc<live_projection::Projection>>::new());
        let preview = text_view(false);
        let zoom = zoom::Zoom::new(&editor, &preview);
        let source_pane = document_pane(&editor);
        let read_pane = document_pane(&preview);
        let source_viewport = zoom_surface::Surface::new(&chrome::cap_width(&editor, &source_pane));
        let read_viewport = zoom_surface::Surface::new(&chrome::cap_width(&preview, &read_pane));
        let body = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&source_viewport)
            .end_child(&read_viewport)
            .resize_start_child(true)
            .resize_end_child(true)
            .wide_handle(true)
            .position(500)
            .build();
        let owner = Rc::new(RefCell::new(Rc::downgrade(host)));
        let note_actions = gio::SimpleActionGroup::new();
        let header = chrome::header("");
        let open = chrome::labeled_action("smd-file-symbolic", "Open note");
        let save = chrome::action_button("smd-save-symbolic", "Save note");
        let folders = gtk::ToggleButton::builder()
            .icon_name("smd-sidebar-symbolic")
            .tooltip_text("Workspace folders")
            .build();
        folders.update_property(&[gtk::accessible::Property::Label("Workspace folders")]);
        folders.add_css_class("header-action");
        let open_folder = chrome::action_button("smd-folder-symbolic", "Open folder");
        header.start.append(&folders);
        let undo = chrome::action_button("smd-undo-symbolic", "Undo");
        let redo = chrome::action_button("smd-redo-symbolic", "Redo");
        for button in [&open_folder, &open, &save, &undo, &redo] {
            button.add_css_class("header-action");
            header.start.append(button);
        }
        let buffer = editor.buffer();
        for (button, property) in [(&undo, "can-undo"), (&redo, "can-redo")] {
            buffer
                .bind_property(property, button, "sensitive")
                .sync_create()
                .build();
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
        let find_button = chrome::action_button("smd-find-symbolic", "Find in note");
        find_button.add_css_class("header-action");
        header.end.append(&find_button);
        let export = chrome::labeled_action("smd-export-symbolic", "Export");
        export.add_css_class("suggested-action");
        header.end.append(&export);
        let fullscreen = gtk::Button::builder()
            .icon_name("smd-fullscreen-symbolic")
            .tooltip_text("Study fullscreen (F11)")
            .action_name("win.study")
            .build();
        fullscreen.add_css_class("icon-button");
        let appearance = chrome::action_button("smd-settings-symbolic", "Settings");
        appearance.add_css_class("header-action");
        header.end.append(&appearance);
        let modes = mode_switcher::Switcher::new();
        let actions = gtk::CenterBox::new();
        actions.add_css_class("document-modes");
        actions.set_start_widget(Some(&modes.widget));
        let view_controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        zoom.controls(&view_controls);
        view_controls.append(&fullscreen);
        actions.set_end_widget(Some(&view_controls));
        let toolbar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        toolbar.append(&actions);
        let surface = gtk::Overlay::new();
        surface.set_child(Some(&body));
        surface.add_overlay(&find::bar(&note_actions, &find_button, &editor, &preview));
        let exit_study = gtk::Button::builder()
            .icon_name("smd-fullscreen-exit-symbolic")
            .tooltip_text("Exit study fullscreen (Esc)")
            .action_name("win.study")
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .visible(false)
            .build();
        exit_study.add_css_class("study-exit");
        exit_study.add_css_class("circular");
        surface.add_overlay(&exit_study);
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
        let source_position = projection.clone();
        let outline = outline::Outline::new(&editor, &preview, move |offset| {
            source_position
                .get()
                .map_or(offset, |editor| editor.to_view(offset))
        });
        let pages = gtk::Stack::new();
        pages.set_vexpand(true);
        pages.add_named(&folder_page, Some("folder"));
        pages.add_named(&outline.widget, Some("contents"));
        let file_section = gtk::ToggleButton::with_label("Folder");
        file_section.set_active(true);
        let contents = gtk::ToggleButton::with_label("Contents");
        contents.set_group(Some(&file_section));
        let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        switcher.add_css_class("mode-switcher");
        switcher.append(&file_section);
        switcher.append(&contents);
        let sidebar_panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
        sidebar_panel.add_css_class("workspace-drawer");
        sidebar_panel.append(
            &gtk::Label::builder()
                .label("Your files")
                .xalign(0.0)
                .css_classes(["workspace-title"])
                .build(),
        );
        sidebar_panel.append(&switcher);
        sidebar_panel.append(&pages);
        let target = owner.clone();
        sidebar_panel.append(&recent::panel(move |file| {
            if let Some(host) = target.borrow().upgrade() {
                host.add(&file, None);
            }
        }));
        let new_window = gtk::Button::with_label("New window");
        new_window.add_css_class("pill");
        new_window.add_css_class("new-window");
        new_window.set_action_name(Some("app.new-window"));
        new_window.set_tooltip_text(Some("New window (Ctrl+N)"));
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
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layout.append(&toolbar);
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
            exporting: Cell::new(false),
            export_dialog_open: Cell::new(false),
            mode: Cell::new(Mode::Read),
            revision: Cell::new(0),
            rendered_revision: Cell::new(None),
            outline_revision: Cell::new(None),
            preview_refresh: RefCell::new(None),
            font_refresh: RefCell::new(None),
            font_anchor: Cell::new(None),
            zoom,
            editor,
            source,
            live,
            projection,
            preview,
            graphics: RefCell::new(None),
            body,
            source_viewport,
            read_viewport,
            read_pane,
            toolbar,
            folders,
            exit_study,
            outline,
        });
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
        for (mode, label, action_name) in [
            (Mode::Live, "Live", "mode-live"),
            (Mode::Source, "Source", "mode-source"),
            (Mode::Read, "Read", "mode-read"),
            (Mode::Split, "Split", "mode-split"),
        ] {
            let button = gtk::ToggleButton::with_label(label);
            button.set_group(group.as_ref());
            if group.is_none() {
                group = Some(button.clone());
            }
            button.set_active(mode == Mode::Read);
            let weak = Rc::downgrade(&document);
            button.connect_toggled(move |button| {
                if button.is_active() {
                    if let Some(document) = weak.upgrade() {
                        document.change_mode(mode);
                    }
                }
            });
            modes.append(&button);
            let action = gio::SimpleAction::new(action_name, None);
            let target = button.downgrade();
            action.connect_activate(move |_, _| {
                if let Some(button) = target.upgrade() {
                    button.set_active(true);
                }
            });
            note_actions.add_action(&action);
        }
        document.change_mode(Mode::Read);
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
        let weak = Rc::downgrade(&document);
        document.preview.connect_left_margin_notify(move |view| {
            if let Some(document) = weak.upgrade() {
                if let Some(graphics) = document.graphics.borrow().as_ref() {
                    graphics
                        .resize_pictures(view.width() - view.left_margin() - view.right_margin());
                }
            }
        });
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
        diagram_click.connect_pressed(move |gesture, presses, x, y| {
            if presses == 2 {
                if let Some(document) = weak.upgrade() {
                    let Some(host) = document.host() else { return };
                    if let Some(graphics) = document.graphics.borrow().as_ref() {
                        if graphics.open_diagram(&host.root, x, y) {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                        }
                    }
                }
            }
        });
        document.preview.add_controller(diagram_click);
        links::connect_reader(&document.preview);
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
        let diagram_click = gtk::GestureClick::new();
        diagram_click.set_button(gdk::BUTTON_PRIMARY);
        diagram_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&document);
        diagram_click.connect_pressed(move |gesture, presses, x, y| {
            if let Some(document) = weak.upgrade() {
                if let Some(projection) = document.projection.get() {
                    if presses == 1
                        && document.mode.get() == Mode::Live
                        && gesture
                            .current_event_state()
                            .contains(gdk::ModifierType::CONTROL_MASK)
                    {
                        if let Some(iter) = links::iter_at(&document.editor, x, y) {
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
                    }
                }
            }
        });
        document.editor.add_controller(diagram_click);
        let weak = Rc::downgrade(&document);
        document.source.connect_changed(move |_| {
            if let Some(document) = weak.upgrade() {
                document
                    .revision
                    .set(document.revision.get().wrapping_add(1));
                document.refresh_later();
            }
        });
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
        for (name, button) in [("open", &open), ("settings", &appearance), ("redo", &redo)] {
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
        self.exit_study.set_visible(fullscreen);
        self.folders.set_active(!fullscreen && sidebar_open);
    }

    fn update_reading_appearance(self: &Rc<Self>, font: &fonts::ReadingFont, resize_math: bool) {
        let rerender = resize_math && self.preview.is_mapped();
        if rerender && self.font_anchor.get().is_none() {
            let viewport = self.preview.visible_rect();
            let (visible, _) = self.preview.line_at_y(viewport.y().max(0));
            self.font_anchor.set(Some((visible.line(), 0.0)));
        }
        self.zoom.apply(font.size());
        if resize_math {
            if let Some(editor) = self.projection.get() {
                editor.appearance(font.size() * self.zoom.factor());
            }
        }
        let extra = (font.size() * self.zoom.factor() * (font.line_height() - 1.0) - 4.0)
            .max(0.0)
            .round() as i32;
        for view in [&self.preview, &self.editor] {
            chrome::set_reading_margins(view, view.width(), font.width());
            view.set_pixels_inside_wrap(extra);
            view.set_pixels_above_lines(extra / 2);
            view.set_pixels_below_lines(extra - extra / 2);
        }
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
                        let (line, alignment) = document.font_anchor.take().unwrap_or_default();
                        if document.preview.is_mapped()
                            && document.rendered_revision.get() != Some(document.revision.get())
                        {
                            document.render();
                            if let Some(iter) = document.preview.buffer().iter_at_line(line) {
                                document
                                    .preview
                                    .downcast_ref::<decorations::ReaderView>()
                                    .unwrap()
                                    .jump(&iter, alignment);
                            }
                        }
                    }
                },
            )));
        }
    }

    fn text(&self) -> glib::GString {
        let buffer = &self.source;
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), true)
    }

    fn is_dirty(&self) -> bool {
        self.text().as_str() != self.saved.borrow().as_str()
    }

    fn change_mode(&self, mode: Mode) {
        self.mode.set(mode);
        let displays_read = matches!(mode, Mode::Read | Mode::Split);
        let displays_source = mode != Mode::Read;
        self.body
            .set_start_child(displays_source.then_some(&self.source_viewport));
        self.body
            .set_end_child(displays_read.then_some(&self.read_viewport));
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
        if displays_read {
            if self.rendered_revision.get() != Some(self.revision.get()) {
                self.render();
            } else {
                self.load_visible_graphics();
            }
        } else {
            self.refresh_source_outline();
            self.editor.grab_focus();
        }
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
                    if document.mode.get() == Mode::Split {
                        document.render();
                    }
                }
            },
        ));
    }

    fn render(&self) {
        let text = self.text();
        let blocks = smd_document::rich_presentation(&text);
        let size = self.reading_size();
        let (buffer, graphics, decorations, headings) = preview_buffer(&blocks, size);
        self.preview
            .downcast_ref::<decorations::ReaderView>()
            .unwrap()
            .install(&buffer, decorations);
        self.outline.install(&text, Some(&buffer), headings);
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
        self.load_visible_graphics();
    }

    fn reading_size(&self) -> f64 {
        fonts::ReadingFont::get().map_or(fonts::DEFAULT_SIZE, |font| font.size())
            * self.zoom.factor()
    }

    fn finish_pinch(self: &Rc<Self>, view: &gtk::TextView, offset: i32, alignment: f64) {
        let Some(font) = fonts::ReadingFont::get() else {
            return;
        };
        if *view == self.preview {
            let line = view.buffer().iter_at_offset(offset).line();
            self.font_anchor.set(Some((line, alignment)));
        }
        self.update_reading_appearance(&font, true);
        let position = if *view == self.editor {
            self.projection
                .get()
                .map_or(offset, |projection| projection.to_view(offset))
        } else {
            offset
        };
        let iter = view.buffer().iter_at_offset(position);
        view.downcast_ref::<decorations::ReaderView>()
            .unwrap()
            .jump(&iter, alignment);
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

    fn notify(&self, text: &str) {
        if let Some(host) = self.host() {
            chrome::toast(&host.root, text, None::<(&str, fn())>);
        }
    }

    fn host(&self) -> Option<Rc<tabs::Window>> {
        self.owner.borrow().upgrade()
    }

    fn open_heading(&self, heading: &str) {
        if heading.trim().is_empty() {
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
            self.notify("Linked heading not found.");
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
                            document.notify(&format!("Could not open link. {error}"));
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
                let target = Rc::downgrade(self);
                let window = Rc::downgrade(&host);
                glib::spawn_future_local(async move {
                    let workspace = root.clone();
                    let path = gio::spawn_blocking(move || {
                        links::resolve_note(&source, &workspace, &relative)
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
                    let Some(path) = path else {
                        document.notify("Could not find the linked note in this workspace.");
                        return;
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
            None => self.notify("This link format is unsupported."),
        }
    }

    fn save(self: &Rc<Self>) {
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
                    Ok(bytes) => document.write_note(content, bytes),
                    Err(error) => {
                        document.saving.set(false);
                        document.notify(&format!("Could not save note. {error}"));
                    }
                }
            }
        });
    }

    fn write_note(self: &Rc<Self>, content: String, bytes: Vec<u8>) {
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
                        document.notify("Note saved");
                    }
                    Err((_, error)) => document.notify(&format!("Could not save note. {error}")),
                }
            },
        );
    }

    fn confirm_close(&self, discard: impl FnOnce() + 'static) {
        let Some(host) = self.host() else { return };
        chrome::prompt(
            &host.root,
            "Discard unsaved changes?",
            "Your edits have not been saved to the file.",
            Some(("Discard changes", discard)),
        );
    }
}

fn text_view(editable: bool) -> gtk::TextView {
    let view = decorations::ReaderView::new();
    view.set_editable(editable);
    view.set_cursor_visible(editable);
    view.set_monospace(editable);
    view.set_left_margin(44);
    view.set_right_margin(44);
    view.set_top_margin(26);
    view.set_bottom_margin(65);
    view.set_pixels_inside_wrap(5);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.add_css_class(if editable {
        "document-source"
    } else {
        "document-read"
    });
    view
}

fn engine_path() -> Option<PathBuf> {
    std::env::var_os("SUPERMD_ENGINE_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|path| path.with_file_name("smd-engine"))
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
    let input = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    input.set_propagation_phase(gtk::PropagationPhase::Capture);
    let adjustment = pane.vadjustment();
    let target = view.downgrade();
    input.connect_scroll(move |controller, _, dy| {
        if let Some(reader) = target.upgrade().and_downcast::<decorations::ReaderView>() {
            reader.cancel_jump();
        }
        let speed = fonts::ReadingFont::get().map_or(1.25, |font| font.touchpad_speed());
        if controller.unit() == gdk::ScrollUnit::Surface && speed != 1.0 {
            adjustment.set_value(adjustment.value() + dy * speed);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    view.add_controller(input);
    pane
}

fn preview_buffer(
    blocks: &[smd_document::Block],
    reading_size: f64,
) -> (
    gtk::TextBuffer,
    Vec<GraphicRange>,
    Vec<decorations::Decoration>,
    Vec<outline::Heading>,
) {
    use decorations::{Decoration, Kind};
    let buffer = gtk::TextBuffer::new(None);
    let table = buffer.tag_table();
    let bold = gtk::TextTag::builder().weight(700).build();
    let italic = gtk::TextTag::builder().style(pango::Style::Italic).build();
    let strike = gtk::TextTag::builder().strikethrough(true).build();
    let code = gtk::TextTag::builder().family("monospace").build();
    let paragraph = gtk::TextTag::builder().pixels_below_lines(12).build();
    let rule_spacing = gtk::TextTag::builder()
        .pixels_above_lines(8)
        .pixels_below_lines(8)
        .build();
    let table_search = gtk::TextTag::builder()
        .name("table-search")
        .invisible(true)
        .build();
    let quote = gtk::TextTag::builder()
        .accumulative_margin(true)
        .left_margin(24)
        .right_margin(24)
        .build();
    let quote_start = gtk::TextTag::builder().pixels_above_lines(13).build();
    let quote_end = gtk::TextTag::builder().pixels_below_lines(13).build();
    let display_math = gtk::TextTag::builder()
        .name("display-graphic")
        .justification(gtk::Justification::Center)
        .pixels_above_lines(9)
        .pixels_below_lines(11)
        .build();
    for tag in [
        &bold,
        &italic,
        &strike,
        &code,
        &paragraph,
        &rule_spacing,
        &table_search,
        &quote,
        &quote_start,
        &quote_end,
        &display_math,
    ] {
        table.add(tag);
    }
    let font_scale = reading_size / fonts::DEFAULT_SIZE;
    let headings: Vec<_> = decorations::HEADINGS
        .into_iter()
        .map(|(scale, weight, above, below)| {
            let tag = gtk::TextTag::builder()
                .weight(weight)
                .scale(scale)
                .pixels_above_lines((above * font_scale).round() as i32)
                .pixels_below_lines((below * font_scale).round() as i32)
                .build();
            table.add(&tag);
            tag
        })
        .collect();
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut links = Vec::new();
    let mut graphics = Vec::new();
    let mut decorations = Vec::new();
    let mut active_callout = None;
    let mut callout_titles = Vec::new();
    let mut outline = Vec::new();
    let mut offset = 0_i32;
    let mut rows = blocks.iter().enumerate().peekable();
    while let Some((index, block)) = rows.next() {
        let start = offset;
        if let Some(heading) = heading(block, start) {
            outline.push(heading);
        }
        let start_byte = text.len();
        if let Some(kind) = block.callout_start.as_deref() {
            active_callout = Some((start, decorations::callout_color(kind)));
        }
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
                ranges.push((&paragraph, start, offset));
                if block.quote_depth > 0 {
                    ranges.push((&quote, start, offset));
                }
                if blocks[end - 1].callout_end {
                    if let Some((begin, accent)) = active_callout.take() {
                        ranges.push((&quote_end, start, offset));
                        decorations.push(Decoration {
                            start: begin,
                            end: offset - 1,
                            kind: Kind::Callout(accent),
                        });
                    }
                }
                continue;
            }
        }
        let svg = block.kind == BlockKind::Code && block.language.eq_ignore_ascii_case("svg");
        let mermaid =
            block.kind == BlockKind::Code && block.language.eq_ignore_ascii_case("mermaid");
        if svg || mermaid {
            let source: String = block.runs.iter().map(|run| run.text.as_str()).collect();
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
            ranges.push((&display_math, start, offset));
        } else if block.kind == BlockKind::Rule {
            text.push('\u{200b}');
            offset += 1;
            decorations.push(Decoration {
                start,
                end: start,
                kind: Kind::Rule,
            });
        } else {
            for run in &block.runs {
                let display = matches!(run.kind, RunKind::DisplayMath | RunKind::Image);
                if display && !text.ends_with('\n') {
                    text.push('\n');
                    offset += 1;
                }
                let start = offset;
                if run.kind == RunKind::Image && run.text.is_empty() {
                    text.push_str("[Image]");
                    offset += 7;
                } else {
                    text.push_str(&run.text);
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
                if run.kind == RunKind::Image {
                    if let Some(target) = run.target.as_ref() {
                        graphics.push(GraphicRange {
                            start,
                            end: offset,
                            content: Graphic::Picture(target.clone(), run.text.clone()),
                        });
                    }
                }
                if display {
                    text.push('\n');
                    offset += 1;
                    ranges.push((&display_math, start, offset));
                }
                if run.marks & BOLD != 0 {
                    ranges.push((&bold, start, offset));
                }
                if run.marks & ITALIC != 0 {
                    ranges.push((&italic, start, offset));
                }
                if run.marks & STRIKE != 0 {
                    ranges.push((&strike, start, offset));
                }
                if run.kind != RunKind::Text && run.kind != RunKind::Image {
                    ranges.push((&code, start, offset));
                }
                if run.kind != RunKind::Image {
                    if let Some(target) = run.target.as_deref() {
                        links.push((target, start, offset));
                    }
                }
            }
        }
        if !text.ends_with('\n') {
            text.push('\n');
            offset += 1;
        }
        let tag = if block.kind == BlockKind::Heading {
            &headings[usize::from(block.level.saturating_sub(1))]
        } else if block.kind == BlockKind::Rule {
            &rule_spacing
        } else {
            &paragraph
        };
        ranges.push((tag, start, offset));
        if block.kind == BlockKind::Heading && block.level == 2 {
            decorations.push(Decoration {
                start,
                end: offset.saturating_sub(1),
                kind: Kind::HeadingRule,
            });
        }
        if block.quote_depth > 0 {
            ranges.push((&quote, start, offset));
        }
        if let Some((begin, accent)) = active_callout {
            if begin == start {
                ranges.push((&quote_start, start, offset));
                let end = start
                    + text[start_byte..]
                        .split('\n')
                        .next()
                        .unwrap_or("")
                        .chars()
                        .count() as i32;
                callout_titles.push((start, end, accent));
            }
            if block.callout_end {
                ranges.push((&quote_end, start, offset));
                decorations.push(Decoration {
                    start: begin,
                    end: offset.saturating_sub(1),
                    kind: Kind::Callout(accent),
                });
                active_callout = None;
            }
        }
    }
    buffer.set_text(&text);
    for (tag, start, end) in ranges {
        buffer.apply_tag(
            tag,
            &buffer.iter_at_offset(start),
            &buffer.iter_at_offset(end),
        );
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
        let tag = gtk::TextTag::builder()
            .weight(760)
            .foreground_rgba(&color)
            .build();
        table.add(&tag);
        buffer.apply_tag(
            &tag,
            &buffer.iter_at_offset(start),
            &buffer.iter_at_offset(end),
        );
    }
    decorations.sort_by_key(|band| band.start);
    (buffer, graphics, decorations, outline)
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
        .title("Open note")
        .modal(true)
        .accept_label("Open")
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
        .unwrap_or_else(|| "Super MD".into());
    let window = chrome::window(app, &title, 600, 640);
    let toolbar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let header = chrome::header(&title);
    let choose = chrome::action_button("smd-folder-symbolic", "Open folder");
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

fn show_launcher(app: &gtk::Application) {
    let window = chrome::window(app, "Super MD", 680, 450);
    let root = gtk::Overlay::new();
    let app = app.downgrade();
    let target = window.downgrade();
    let open = Rc::new(move |file: gio::File| {
        if let (Some(app), Some(window)) = (app.upgrade(), target.upgrade()) {
            if tabs::open_new(&app, &file, None).is_some() {
                window.close();
            }
        }
    });
    let button = gtk::Button::with_label("Open note");
    button.add_css_class("suggested-action");
    button.add_css_class("pill");
    let target = window.downgrade();
    let pick = open.clone();
    button.connect_clicked(move |_| {
        if let Some(window) = target.upgrade() {
            let pick = pick.clone();
            pick_note(&window, move |file| pick(file));
        }
    });
    let folder = gtk::Button::with_label("Open folder");
    folder.add_css_class("pill");
    let target = window.downgrade();
    folder.connect_clicked(move |_| {
        let Some(window) = target.upgrade() else {
            return;
        };
        let target = target.clone();
        let dialog = gtk::FileDialog::builder()
            .title("Open workspace folder")
            .build();
        dialog.select_folder(Some(&window), gio::Cancellable::NONE, move |result| {
            if let (Ok(folder), Some(window)) = (result, target.upgrade()) {
                if let Some(app) = window.application() {
                    show_folder(&app, folder);
                    window.close();
                }
            }
        });
    });
    let choices = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    choices.set_halign(gtk::Align::Center);
    choices.append(&button);
    choices.append(&folder);
    let launcher = gtk::Box::new(gtk::Orientation::Vertical, 18);
    launcher.add_css_class("launcher-choices");
    launcher.set_halign(gtk::Align::Center);
    launcher.set_valign(gtk::Align::Center);
    launcher.set_vexpand(true);
    launcher.append(&choices);
    launcher.append(&recent::panel(move |file| open(file)));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&chrome::header("Super MD").handle);
    content.append(&launcher);
    root.set_child(Some(&content));
    window.set_child(Some(&root));
    tabs::connect_launcher_drop(&window);
    window.present();
}

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("dev.supermd.LinuxPreview")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    for (action, accelerators) in [
        ("note.save", &["<Control>s"][..]),
        ("note.open", &["<Control>o"]),
        ("note.settings", &["<Control>comma"]),
        ("note.redo", &["<Control>y"]),
        ("note.find", &["<Control>f"]),
        ("note.search-workspace", &["<Control><Shift>f"]),
        ("note.find-next", &["F3"]),
        ("note.find-previous", &["<Shift>F3"]),
        ("note.mode-live", &["<Control><Alt>1"]),
        ("note.mode-source", &["<Control><Alt>2"]),
        ("note.mode-read", &["<Control><Alt>3"]),
        ("note.mode-split", &["<Control><Alt>4"]),
        (
            "note.zoom-in",
            &["<Control>plus", "<Control>equal", "<Control>KP_Add"],
        ),
        ("note.zoom-out", &["<Control>minus", "<Control>KP_Subtract"]),
        ("note.zoom-reset", &["<Control>0", "<Control>KP_0"]),
        ("app.new-window", &["<Control>n", "<Control><Shift>n"]),
        ("win.study", &["F11"]),
    ] {
        app.set_accels_for_action(action, accelerators);
    }
    app.connect_startup(|_| {
        if let Some(display) = gdk::Display::default() {
            chrome::load_icons(&display);
            fonts::register_bundled();
            appearance::Skin::install(&display);
        }
    });
    app.connect_open(|app, files, _| {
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
            show_launcher(&app);
        }
    });
    app.add_action(&new_window);
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else {
            show_launcher(app);
        }
    });
    app.run()
}
