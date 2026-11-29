mod exports;
mod graphics;
mod live;
mod mermaid;

use adw::prelude::*;
use graphics::{Graphic, GraphicRange, GraphicsPreview};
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
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    file: gio::File,
    etag: RefCell<Option<glib::GString>>,
    saved: RefCell<String>,
    saving: Cell<bool>,
    exporting: Cell<bool>,
    export_dialog: RefCell<Option<gtk::FileChooserNative>>,
    mode: Cell<Mode>,
    preview_refresh: RefCell<Option<glib::SourceId>>,
    editor: gtk::TextView,
    live: Rc<live::LiveEditor>,
    preview: gtk::TextView,
    graphics: RefCell<Option<Rc<GraphicsPreview>>>,
    source_pane: gtk::ScrolledWindow,
    read_pane: gtk::ScrolledWindow,
}

impl DocumentWindow {
    fn show(app: &adw::Application, file: &gio::File) {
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
        let body = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&source_pane)
            .end_child(&read_pane)
            .resize_start_child(true)
            .resize_end_child(true)
            .wide_handle(true)
            .position(500)
            .build();
        let title = adw::WindowTitle::new(
            &file.basename().map_or_else(
                || "Super MD".to_owned(),
                |path| path.to_string_lossy().into_owned(),
            ),
            "",
        );
        let title_bar = adw::HeaderBar::new();
        title_bar.set_title_widget(Some(&title));
        let open = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text("Open note")
            .build();
        let save = gtk::Button::builder()
            .icon_name("document-save-symbolic")
            .tooltip_text("Save note")
            .build();
        title_bar.pack_start(&open);
        let export = gtk::Button::builder()
            .icon_name("document-send-symbolic")
            .tooltip_text("Export PDF")
            .build();
        title_bar.pack_end(&export);
        title_bar.pack_end(&save);
        let modes = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        modes.add_css_class("mode-switcher");
        modes.set_halign(gtk::Align::Center);
        let actions = gtk::CenterBox::new();
        actions.add_css_class("document-modes");
        actions.set_center_widget(Some(&modes));
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&title_bar);
        toolbar.add_top_bar(&actions);
        toolbar.set_content(Some(&body));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&toolbar));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Super MD")
            .default_width(1100)
            .default_height(820)
            .content(&toasts)
            .build();
        let document = Rc::new(Self {
            window,
            toasts,
            file: file.clone(),
            etag: RefCell::new(etag),
            saved: RefCell::new(text),
            saving: Cell::new(false),
            exporting: Cell::new(false),
            export_dialog: RefCell::new(None),
            mode: Cell::new(Mode::Read),
            preview_refresh: RefCell::new(None),
            editor,
            live,
            preview,
            graphics: RefCell::new(None),
            source_pane,
            read_pane,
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
                        if graphics.open_diagram(&document.window, x, y) {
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
        self.source_pane.set_visible(mode != Mode::Read);
        let displays_read = matches!(mode, Mode::Read | Mode::Split);
        let live = mode == Mode::Live;
        self.editor.set_monospace(!live);
        if live {
            self.editor.add_css_class("document-live");
        } else {
            self.editor.remove_css_class("document-live");
        }
        self.live.set_enabled(live);
        self.read_pane.set_visible(displays_read);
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
        self.toasts.add_toast(document_toast(text));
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
        let dialog = gtk::MessageDialog::builder()
            .transient_for(&self.window)
            .modal(true)
            .text("Discard unsaved changes?")
            .secondary_text("Your edits have not been saved to the file.")
            .build();
        dialog.add_button("Keep editing", gtk::ResponseType::Cancel);
        dialog.add_button("Discard changes", gtk::ResponseType::Reject);
        dialog.set_default_response(gtk::ResponseType::Cancel);
        let weak = Rc::downgrade(self);
        dialog.connect_response(move |dialog, response| {
            dialog.close();
            if response == gtk::ResponseType::Reject {
                if let Some(document) = weak.upgrade() {
                    document.window.destroy();
                }
            }
        });
        dialog.present();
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

fn document_toast(text: &str) -> adw::Toast {
    let toast = adw::Toast::new(text);
    toast.set_use_markup(false);
    toast.set_timeout(5);
    let label = gtk::Label::new(Some(text));
    label.add_css_class("document-toast-text");
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_max_width_chars(48);
    toast.set_custom_title(Some(&label));
    toast
}

fn document_pane(view: &gtk::TextView) -> gtk::ScrolledWindow {
    let clamp = adw::ClampScrollable::builder()
        .maximum_size(1220)
        .tightening_threshold(1000)
        .child(view)
        .build();
    gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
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

fn show_error(app: &adw::Application, title: &str, detail: &str) {
    let dialog = gtk::MessageDialog::builder()
        .text(title)
        .secondary_text(detail)
        .modal(true)
        .build();
    dialog.set_application(Some(app));
    if let Some(window) = app.active_window() {
        dialog.set_transient_for(Some(&window));
    }
    dialog.add_button("Close", gtk::ResponseType::Close);
    dialog.connect_response(|dialog, _| dialog.close());
    dialog.present();
}

fn choose_file(app: &adw::Application, parent: &impl IsA<gtk::Window>) {
    let chooser = gtk::FileChooserNative::builder()
        .title("Open note")
        .transient_for(parent)
        .modal(true)
        .accept_label("Open")
        .build();
    let app = app.clone();
    let active = RefCell::new(Some(chooser.clone()));
    chooser.connect_response(move |chooser, response| {
        if response == gtk::ResponseType::Accept {
            if let Some(file) = chooser.file() {
                DocumentWindow::show(&app, &file);
            }
        }
        active.take();
        chooser.destroy();
    });
    chooser.show();
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("dev.supermd.LinuxPreview")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.set_accels_for_action("win.save", &["<Control>s"]);
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_data(include_str!("style.css"));
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    app.connect_open(|app, files, _| {
        for file in files {
            DocumentWindow::show(app, file);
        }
    });
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Super MD")
            .default_width(680)
            .default_height(450)
            .build();
        let button = gtk::Button::with_label("Open note");
        button.add_css_class("suggested-action");
        button.add_css_class("pill");
        button.set_halign(gtk::Align::Center);
        button.set_valign(gtk::Align::Center);
        let app = app.clone();
        let weak = window.downgrade();
        button.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                choose_file(&app, &window);
            }
        });
        window.set_content(Some(&button));
        window.present();
    });
    app.run()
}
