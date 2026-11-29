use crate::{chrome, engine_path, DocumentWindow};
use gtk::prelude::*;
use gtk::{gio, pango};
use std::cell::Cell;
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;

const PAPER: [(&str, &str); 11] = [
    ("A3", "a3"),
    ("A4", "a4"),
    ("A5", "a5"),
    ("A6", "a6"),
    ("B4 (ISO)", "iso-b4"),
    ("B5 (ISO)", "iso-b5"),
    ("B6 (ISO)", "iso-b6"),
    ("Letter", "letter"),
    ("Legal", "legal"),
    ("Tabloid", "tabloid"),
    ("Executive", "executive"),
];

struct PdfControls {
    paper: gtk::DropDown,
    font: gtk::FontDialogButton,
    margin: gtk::Scale,
    text: gtk::Scale,
    line: gtk::Scale,
    paragraph: gtk::Scale,
    page_numbers: gtk::Switch,
    themed: gtk::Switch,
}

impl PdfControls {
    fn new(form: &gtk::Box, options: &serde_json::Value) -> Self {
        let paper = gtk::DropDown::from_strings(&PAPER.map(|(name, _)| name));
        let code = options["pageSize"].as_str().unwrap_or("a4");
        paper.set_selected(PAPER.iter().position(|(_, key)| *key == code).unwrap_or(1) as u32);
        add_field(form, "Page size", &paper);
        let picker = gtk::FontDialog::builder().title("Document font").build();
        let font = gtk::FontDialogButton::new(Some(picker));
        font.set_level(gtk::FontLevel::Family);
        font.set_use_size(false);
        let family = options["fontFamily"].as_str().unwrap_or("Manrope");
        let mut description = pango::FontDescription::new();
        description.set_family(family);
        font.set_font_desc(&description);
        add_field(form, "Document font", &font);
        let margin = slider(
            form,
            "Margins (mm)",
            (4.0, 60.0, 1.0),
            options["margin"].as_f64().unwrap_or(14.0),
            0,
        );
        let text = slider(
            form,
            "Text size (pt)",
            (5.0, 24.0, 0.5),
            options["fontSize"].as_f64().unwrap_or(10.5),
            1,
        );
        let line = slider(
            form,
            "Line spacing",
            (0.9, 2.2, 0.05),
            options["lineHeight"].as_f64().unwrap_or(1.5),
            2,
        );
        let paragraph = slider(
            form,
            "Paragraph spacing",
            (0.0, 3.0, 0.1),
            options["paragraphSpacing"].as_f64().unwrap_or(0.65),
            2,
        );
        let page_numbers = gtk::Switch::builder()
            .active(options["pageNumbers"].as_bool().unwrap_or(true))
            .build();
        add_field(form, "Page numbers", &page_numbers);
        let themed = gtk::Switch::builder()
            .active(options["themed"].as_bool().unwrap_or(false))
            .build();
        add_field(form, "Light Material theme", &themed);
        Self {
            paper,
            font,
            margin,
            text,
            line,
            paragraph,
            page_numbers,
            themed,
        }
    }

    fn options(&self) -> serde_json::Value {
        let font = self.font.font_desc().and_then(|font| font.family());
        serde_json::json!({
            "pageSize": PAPER[self.paper.selected().min(PAPER.len() as u32 - 1) as usize].1,
            "fontFamily": font.as_deref().unwrap_or("Manrope"),
            "margin": self.margin.value(), "fontSize": self.text.value(),
            "lineHeight": self.line.value(), "paragraphSpacing": self.paragraph.value(),
            "pageNumbers": self.page_numbers.is_active(), "themed": self.themed.is_active(),
        })
    }
}

fn add_field(form: &gtk::Box, label: &str, field: &impl IsA<gtk::Widget>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("appearance-row");
    let title = gtk::Label::builder()
        .label(label)
        .hexpand(true)
        .xalign(0.0)
        .build();
    field
        .as_ref()
        .update_property(&[gtk::accessible::Property::Label(label)]);
    row.append(&title);
    row.append(field);
    form.append(&row);
}

fn slider(
    form: &gtk::Box,
    label: &str,
    range: (f64, f64, f64),
    value: f64,
    digits: i32,
) -> gtk::Scale {
    let control = gtk::Scale::with_range(gtk::Orientation::Horizontal, range.0, range.1, range.2);
    control.add_css_class("expressive-slider");
    control.set_width_request(305);
    control.set_draw_value(true);
    control.set_value_pos(gtk::PositionType::Right);
    control.set_digits(digits);
    control.set_value(value);
    add_field(form, label, &control);
    control
}

fn options_path() -> std::path::PathBuf {
    gtk::glib::user_config_dir().join("super-md/native-gtk-pdf.json")
}

fn save_options(options: &serde_json::Value) -> std::io::Result<()> {
    let path = options_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    gio::File::for_path(&path)
        .replace_contents(
            options.to_string().as_bytes(),
            None,
            false,
            gio::FileCreateFlags::PRIVATE,
            gio::Cancellable::NONE,
        )
        .map_err(std::io::Error::other)?;
    Ok(())
}

impl DocumentWindow {
    pub(super) fn choose_pdf(self: &Rc<Self>) {
        if self.exporting.get() || self.export_dialog_open.get() {
            return;
        }
        let Some(engine) = engine_path() else {
            self.notify("The native PDF engine is unavailable.");
            return;
        };
        let options = std::fs::read(options_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let form = gtk::Box::new(gtk::Orientation::Vertical, 7);
        let controls = PdfControls::new(&form, &options);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&form)
            .max_content_height((self.root.height() - 190).max(220).min(585))
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.add_css_class("appearance-content");
        body.append(&scroll);
        let next = gtk::Button::with_label("Choose destination");
        next.add_css_class("pill");
        next.add_css_class("suggested-action");
        body.append(&next);
        let weak = Rc::downgrade(self);
        self.export_dialog_open.set(true);
        let closed = chrome::dialog(
            &self.root,
            "Export PDF",
            &body,
            chrome::DialogSize::Centered(625),
            move || {
                if let Some(document) = weak.upgrade() {
                    document.export_dialog_open.set(false);
                }
            },
        );
        let weak = Rc::downgrade(self);
        next.connect_clicked(move |_| {
            if let Some(document) = weak.upgrade() {
                let options = controls.options();
                closed();
                if let Err(error) = save_options(&options) {
                    document.notify(&format!("Could not save PDF settings. {error}"));
                }
                document.pick_pdf_output(&engine, options);
            }
        });
    }

    fn pick_pdf_output(self: &Rc<Self>, engine: &Path, options: serde_json::Value) {
        let dialog = gtk::FileDialog::builder()
            .title("Export PDF")
            .modal(true)
            .accept_label("Export")
            .build();
        let name = self
            .file
            .basename()
            .and_then(|path| {
                path.file_stem()
                    .map(|part| format!("{}.pdf", part.to_string_lossy()))
            })
            .unwrap_or_else(|| "Note.pdf".into());
        dialog.set_initial_name(Some(&name));
        if let Some(parent) = self.file.parent() {
            dialog.set_initial_folder(Some(&parent));
        }
        let weak = Rc::downgrade(self);
        let engine = engine.to_owned();
        self.export_dialog_open.set(true);
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let Some(document) = weak.upgrade() {
                document.export_dialog_open.set(false);
                if let Ok(file) = result {
                    if let Some(output) = file.path() {
                        document.export_pdf(&engine, &output, options);
                    } else {
                        document.notify("Choose a local folder for the PDF.");
                    }
                }
            }
        });
    }

    fn export_pdf(self: &Rc<Self>, engine: &Path, output: &Path, options: serde_json::Value) {
        let name = output.file_name().unwrap_or_default().to_string_lossy();
        if !output
            .extension()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case("pdf"))
        {
            self.notify("Choose a filename ending in .pdf.");
            return;
        }
        if self.file.equal(&gio::File::for_path(output)) || self.exporting.get() {
            return;
        }
        let assets: std::collections::HashMap<_, _> = self
            .format
            .assets()
            .filter_map(|(key, data)| data.split_once(',').map(|(_, base64)| (key, base64)))
            .collect();
        let input =
            serde_json::json!({ "content": self.text().as_str(), "assets": assets, "options": options }).to_string();
        let Ok(process) = gio::Subprocess::newv(
            &[
                engine.as_os_str(),
                OsStr::new("export-json"),
                output.as_os_str(),
            ],
            gio::SubprocessFlags::STDIN_PIPE
                | gio::SubprocessFlags::STDOUT_SILENCE
                | gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            self.notify("Could not start the PDF export.");
            return;
        };
        self.exporting.set(true);
        let cancelled = Rc::new(Cell::new(false));
        let cancel = cancelled.clone();
        let worker = process.clone();
        let dismiss = chrome::toast(
            &self.root,
            "Typesetting PDF…",
            Some(("Cancel", move || {
                cancel.set(true);
                worker.force_exit();
            })),
        );
        let finished = process.clone();
        let weak = Rc::downgrade(self);
        let success = format!("Exported {name}");
        process.communicate_utf8_async(Some(input), gio::Cancellable::NONE, move |result| {
            dismiss();
            if let Some(document) = weak.upgrade() {
                document.exporting.set(false);
                if result.is_ok() && finished.is_successful() {
                    document.notify(&success);
                } else if cancelled.get() {
                    document.notify("PDF export canceled.");
                } else {
                    document.notify("Could not export the PDF.");
                }
            }
        });
    }
}
