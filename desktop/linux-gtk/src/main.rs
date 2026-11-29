mod chrome;
mod diagram_viewer;
mod exports;
mod find;
mod fonts;
mod graphics;
mod live;
mod motion;
mod workspace;

use graphics::{Graphic, GraphicRange, GraphicsPreview};
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use smd_document::{BlockKind, MathSnippet, RunKind, BOLD, ITALIC, STRIKE};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Read,
    Live,
    Source,
    Split,
}

struct DocumentWindow {
    window: gtk::ApplicationWindow,
    root: gtk::Overlay,
    file: gio::File,
    etag: RefCell<Option<glib::GString>>,
    saved: RefCell<String>,
    saving: Cell<bool>,
    exporting: Cell<bool>,
    export_dialog_open: Cell<bool>,
    mode: Cell<Mode>,
    preview_refresh: RefCell<Option<glib::SourceId>>,
    editor: gtk::TextView,
    live: Rc<live::LiveEditor>,
    preview: gtk::TextView,
    graphics: RefCell<Option<Rc<GraphicsPreview>>>,
    body: gtk::Paned,
    source_viewport: gtk::Overlay,
    read_viewport: gtk::Overlay,
    read_pane: gtk::ScrolledWindow,
}

impl DocumentWindow {
    fn show(app: &gtk::Application, file: &gio::File) {
        Self::show_in_workspace(app, file, file.parent().map(workspace::Location::new));
    }

    fn show_in_workspace(
        app: &gtk::Application,
        file: &gio::File,
        location: Option<workspace::Location>,
    ) {
        let reading_font = fonts::ReadingFont::get();
        let (bytes, etag) = match file.load_contents(gio::Cancellable::NONE) {
            Ok(contents) => contents,
            Err(error) => {
                show_error(app, "Could not open note", &error.to_string());
                return;
            }
        };
        let Ok(text) = String::from_utf8(bytes.as_ref().to_vec()) else {
            show_error(
                app,
                "Could not open note",
                "The document is not valid UTF-8.",
            );
            return;
        };
        if text.contains('\0') {
            show_error(
                app,
                "Could not open note",
                "Open a Markdown or plain text document.",
            );
            return;
        }
        let editor = text_view(true);
        editor.buffer().set_enable_undo(false);
        editor.buffer().set_text(&text);
        editor.buffer().set_enable_undo(true);
        let live = live::LiveEditor::attach(editor.buffer());
        let preview = text_view(false);
        let source_pane = document_pane(&editor);
        let read_pane = document_pane(&preview);
        let source_viewport = chrome::cap_width(&editor, &source_pane);
        let read_viewport = chrome::cap_width(&preview, &read_pane);
        let body = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&source_viewport)
            .end_child(&read_viewport)
            .resize_start_child(true)
            .resize_end_child(true)
            .wide_handle(true)
            .position(500)
            .build();
        let title = file.basename().map_or_else(
            || "Super MD".to_owned(),
            |path| path.to_string_lossy().into_owned(),
        );
        let window = chrome::window(app, &title, 1100, 820);
        let header = chrome::header(&window, &title);
        let open = chrome::action_button("smd-file-symbolic", "Open note");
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
        let edit_buffer = buffer.clone();
        undo.connect_clicked(move |_| edit_buffer.undo());
        redo.connect_clicked(move |_| buffer.redo());
        let find_button = chrome::action_button("smd-find-symbolic", "Find in note");
        find_button.add_css_class("header-action");
        header.end.append(&find_button);
        let export = chrome::action_button("smd-export-symbolic", "Export PDF");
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
        let modes = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        modes.add_css_class("mode-switcher");
        modes.set_halign(gtk::Align::Center);
        let actions = gtk::CenterBox::new();
        actions.add_css_class("document-modes");
        actions.set_start_widget(Some(&modes));
        actions.set_end_widget(Some(&fullscreen));
        let toolbar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        toolbar.append(&header.handle);
        toolbar.append(&actions);
        toolbar.append(&find::bar(&window, &find_button, &editor, &preview));
        let surface = gtk::Overlay::new();
        surface.set_child(Some(&body));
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
        let app_window = app.clone();
        sidebar.set_child(Some(&workspace::sidebar(
            &window,
            &open_folder,
            location,
            move |file, location| {
                Self::show_in_workspace(&app_window, &file, Some(location));
            },
        )));
        let folder_toggle = folders.clone();
        open_folder.connect_clicked(move |_| folder_toggle.set_active(true));
        let target = sidebar.downgrade();
        folders.connect_toggled(move |button| {
            if let Some(sidebar) = target.upgrade() {
                let open = button.is_active();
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
        let root = gtk::Overlay::new();
        root.set_child(Some(&layout));
        window.set_child(Some(&root));
        let study = gio::SimpleAction::new("study", None);
        let target = window.downgrade();
        let layer = root.downgrade();
        study.connect_activate(move |_, _| {
            if let Some(window) = target.upgrade().filter(|_| {
                layer
                    .upgrade()
                    .is_none_or(|root| !chrome::modal_open(&root))
            }) {
                if window.is_fullscreen() {
                    window.unfullscreen();
                } else {
                    window.fullscreen();
                }
            }
        });
        window.add_action(&study);
        window.connect_fullscreened_notify(move |window| {
            let fullscreen = window.is_fullscreen();
            toolbar.set_visible(!fullscreen);
            exit_study.set_visible(fullscreen);
            if fullscreen {
                folders.set_active(false);
            }
        });
        let keys = gtk::EventControllerKey::new();
        let target = window.downgrade();
        let layer = root.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(window) = target.upgrade().filter(|window| {
                    window.is_fullscreen()
                        && layer
                            .upgrade()
                            .is_none_or(|root| !chrome::modal_open(&root))
                }) {
                    window.unfullscreen();
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
        let document = Rc::new(Self {
            window,
            root,
            file: file.clone(),
            etag: RefCell::new(etag),
            saved: RefCell::new(text),
            saving: Cell::new(false),
            exporting: Cell::new(false),
            export_dialog_open: Cell::new(false),
            mode: Cell::new(Mode::Read),
            preview_refresh: RefCell::new(None),
            editor,
            live,
            preview,
            graphics: RefCell::new(None),
            body,
            source_viewport,
            read_viewport,
            read_pane,
        });
        appearance.set_sensitive(reading_font.is_some());
        let target = Rc::downgrade(&document);
        appearance.connect_clicked(move |_| {
            if let (Some(document), Some(settings)) = (target.upgrade(), reading_font.as_ref()) {
                let weak = Rc::downgrade(&document);
                settings.present(&document.root, move |text| {
                    if let Some(document) = weak.upgrade() {
                        document.notify(text);
                    }
                });
            }
        });
        let mut group: Option<gtk::ToggleButton> = None;
        for (mode, label) in [
            (Mode::Read, "Read"),
            (Mode::Live, "Live"),
            (Mode::Source, "Source"),
            (Mode::Split, "Split"),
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
        }
        document.change_mode(Mode::Read);
        let weak = Rc::downgrade(&document);
        document.preview.connect_map(move |_| {
            if let Some(document) = weak.upgrade() {
                document.load_visible_graphics();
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
                    if let Some(graphics) = document.graphics.borrow().as_ref() {
                        if graphics.open_diagram(&document.root, x, y) {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                        }
                    }
                }
            }
        });
        document.preview.add_controller(diagram_click);
        let weak = Rc::downgrade(&document);
        document.editor.buffer().connect_changed(move |_| {
            if let Some(document) = weak.upgrade() {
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
                document.choose_pdf();
            }
        });
        let app = app.clone();
        let parent = document.window.downgrade();
        open.connect_clicked(move |_| {
            if let Some(parent) = parent.upgrade() {
                choose_file(&app, &parent);
            }
        });
        let save_action = gio::SimpleAction::new("save", None);
        let weak = Rc::downgrade(&document);
        save_action.connect_activate(move |_, _| {
            if let Some(document) = weak.upgrade() {
                document.save();
            }
        });
        document.window.add_action(&save_action);
        let weak = Rc::downgrade(&document);
        document.window.connect_close_request(move |_| {
            let Some(document) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if document.saving.get() {
                document.notify("Finishing save…");
                return glib::Propagation::Stop;
            }
            if document.exporting.get() {
                document.notify("Finish or cancel the PDF export before closing.");
                return glib::Propagation::Stop;
            }
            if !document.is_dirty() {
                return glib::Propagation::Proceed;
            }
            document.confirm_close();
            glib::Propagation::Stop
        });
        // Keep the controller alive with the window, then release it when the
        // window leaves the app. Signal handlers above use weak references.
        let controller = Cell::new(Some(Rc::clone(&document)));
        document.window.connect_unrealize(move |_| {
            controller.take();
        });
        document.window.present();
    }

    fn text(&self) -> glib::GString {
        let buffer = self.editor.buffer();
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
        } else {
            self.editor.remove_css_class("document-live");
        }
        self.live.set_enabled(live);
        if displays_read {
            self.render();
        } else {
            self.graphics.take();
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
        let blocks = smd_document::presentation(&self.text());
        let (buffer, graphics) = preview_buffer(&blocks);
        self.preview.set_buffer(Some(&buffer));
        self.graphics
            .replace(GraphicsPreview::new(&self.preview, &buffer, graphics));
        self.load_visible_graphics();
    }

    fn load_visible_graphics(&self) {
        if let Some(preview) = self.graphics.borrow().as_ref() {
            preview.schedule();
        }
    }

    fn notify(&self, text: &str) {
        chrome::toast(&self.root, text, None::<(&str, fn())>);
    }

    fn save(self: &Rc<Self>) {
        if self.saving.replace(true) {
            return;
        }
        let content = self.text().to_string();
        let weak = Rc::downgrade(self);
        self.file.replace_contents_async(
            content.clone().into_bytes(),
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

    fn confirm_close(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        chrome::prompt(
            &self.root,
            "Discard unsaved changes?",
            "Your edits have not been saved to the file.",
            Some(("Discard changes", move || {
                if let Some(document) = weak.upgrade() {
                    document.window.destroy();
                }
            })),
        );
    }
}

fn text_view(editable: bool) -> gtk::TextView {
    let view = gtk::TextView::builder()
        .editable(editable)
        .cursor_visible(editable)
        .monospace(editable)
        .left_margin(44)
        .right_margin(44)
        .top_margin(26)
        .bottom_margin(65)
        .pixels_inside_wrap(5)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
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
    gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(view)
        .build()
}

fn preview_buffer(blocks: &[smd_document::Block]) -> (gtk::TextBuffer, Vec<GraphicRange>) {
    let buffer = gtk::TextBuffer::new(None);
    let table = buffer.tag_table();
    let bold = gtk::TextTag::builder().weight(700).build();
    let italic = gtk::TextTag::builder().style(pango::Style::Italic).build();
    let strike = gtk::TextTag::builder().strikethrough(true).build();
    let code = gtk::TextTag::builder().family("monospace").build();
    let link = gtk::TextTag::builder()
        .underline(pango::Underline::Single)
        .build();
    let paragraph = gtk::TextTag::builder().pixels_below_lines(12).build();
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
        &link,
        &paragraph,
        &display_math,
    ] {
        table.add(tag);
    }
    let headings: Vec<_> = (0..6)
        .map(|level| {
            let tag = gtk::TextTag::builder()
                .weight(700)
                .scale(1.62 - f64::from(level) * 0.09)
                .pixels_above_lines(15)
                .pixels_below_lines(10)
                .build();
            table.add(&tag);
            tag
        })
        .collect();
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut graphics = Vec::new();
    let mut offset = 0_i32;
    for block in blocks {
        let start = offset;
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
            continue;
        }
        if block.kind == BlockKind::Rule {
            text.push_str("────────");
            offset += 8;
        }
        for run in &block.runs {
            let display = run.kind == RunKind::DisplayMath;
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
            if matches!(run.kind, RunKind::Math | RunKind::DisplayMath) && run.text.len() <= 8192 {
                graphics.push(GraphicRange {
                    start,
                    end: offset,
                    content: Graphic::Formula(MathSnippet {
                        tex: run.text.clone(),
                        display,
                    }),
                });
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
            if run.kind == RunKind::Text && run.target.is_some() {
                ranges.push((&link, start, offset));
            }
        }
        if !text.ends_with('\n') {
            text.push('\n');
            offset += 1;
        }
        let tag = if block.kind == BlockKind::Heading {
            &headings[usize::from(block.level.saturating_sub(1))]
        } else {
            &paragraph
        };
        ranges.push((tag, start, offset));
    }
    buffer.set_text(&text);
    for (tag, start, end) in ranges {
        buffer.apply_tag(
            tag,
            &buffer.iter_at_offset(start),
            &buffer.iter_at_offset(end),
        );
    }
    (buffer, graphics)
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
    body.append(&chrome::header(&window, title).handle);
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

fn choose_file(app: &gtk::Application, parent: &impl IsA<gtk::Window>) {
    let chooser = gtk::FileDialog::builder()
        .title("Open note")
        .modal(true)
        .accept_label("Open")
        .build();
    let app = app.clone();
    chooser.open(
        Some(parent.as_ref()),
        gio::Cancellable::NONE,
        move |result| {
            if let Ok(file) = result {
                DocumentWindow::show(&app, &file);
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
    let header = chrome::header(&window, &title);
    let choose = chrome::action_button("smd-folder-symbolic", "Open folder");
    choose.add_css_class("header-action");
    header.start.append(&choose);
    toolbar.append(&header.handle);
    let app = app.clone();
    toolbar.append(&workspace::sidebar(
        &window,
        &choose,
        Some(workspace::Location::new(folder)),
        move |file, location| {
            DocumentWindow::show_in_workspace(&app, &file, Some(location));
        },
    ));
    let root = gtk::Overlay::new();
    root.set_child(Some(&toolbar));
    window.set_child(Some(&root));
    window.present();
}

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("dev.supermd.LinuxPreview")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.set_accels_for_action("win.save", &["<Control>s"]);
    app.set_accels_for_action("win.find", &["<Control>f"]);
    app.set_accels_for_action("win.study", &["F11"]);
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_data(include_str!("style.css"));
        if let Some(display) = gdk::Display::default() {
            chrome::load_icons(&display);
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    app.connect_open(|app, files, _| {
        for file in files {
            if file.query_file_type(gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
                == gio::FileType::Directory
            {
                show_folder(app, file.clone());
            } else {
                DocumentWindow::show(app, file);
            }
        }
    });
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let window = chrome::window(app, "Super MD", 680, 450);
        let button = gtk::Button::with_label("Open note");
        button.add_css_class("suggested-action");
        button.add_css_class("pill");
        button.set_halign(gtk::Align::Center);
        button.set_valign(gtk::Align::Center);
        let open_app = app.clone();
        let weak = window.downgrade();
        button.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                choose_file(&open_app, &window);
            }
        });
        let folder = gtk::Button::with_label("Open folder");
        folder.add_css_class("pill");
        let app = app.clone();
        let weak = window.downgrade();
        folder.connect_clicked(move |_| {
            let Some(window) = weak.upgrade() else { return };
            let app = app.clone();
            let dialog = gtk::FileDialog::builder()
                .title("Open workspace folder")
                .build();
            dialog.select_folder(Some(&window), gio::Cancellable::NONE, move |result| {
                if let Ok(folder) = result {
                    show_folder(&app, folder);
                }
            });
        });
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        choices.set_halign(gtk::Align::Center);
        choices.set_valign(gtk::Align::Center);
        choices.append(&button);
        choices.append(&folder);
        choices.set_vexpand(true);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&chrome::header(&window, "Super MD").handle);
        content.append(&choices);
        let root = gtk::Overlay::new();
        root.set_child(Some(&content));
        window.set_child(Some(&root));
        window.present();
    });
    app.run()
}
