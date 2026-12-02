use crate::{bundle, chrome, engine_path, DocumentWindow};
use gtk::prelude::*;
use gtk::{gio, glib};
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

#[derive(Clone, Copy)]
enum Output {
    Pdf,
    Note(bundle::Export),
}

impl Output {
    const OPTIONS: [(&'static str, Self); 4] = [
        ("PDF", Self::Pdf),
        ("Portable SMD", Self::Note(bundle::Export::Portable)),
        ("Markdown", Self::Note(bundle::Export::Markdown)),
        ("Markdown ZIP", Self::Note(bundle::Export::Archive)),
    ];

    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Note(bundle::Export::Portable) => "smd",
            Self::Note(bundle::Export::Markdown) => "md",
            Self::Note(bundle::Export::Archive) => "zip",
        }
    }
}

struct PdfControls {
    paper: crate::choice::ChoiceField,
    font: crate::choice::FontField,
    margin: crate::slider::Slider,
    text: crate::slider::Slider,
    line: crate::slider::Slider,
    paragraph: crate::slider::Slider,
    page_numbers: gtk::Switch,
    themed: gtk::Switch,
}

impl PdfControls {
    fn new(form: &gtk::Box, options: &serde_json::Value) -> Self {
        let paper = crate::choice::ChoiceField::from_strings(&PAPER.map(|(name, _)| name));
        let code = options["pageSize"].as_str().unwrap_or("a4");
        paper.set_selected(PAPER.iter().position(|(_, key)| *key == code).unwrap_or(1) as u32);
        add_field(form, "Page size", paper.widget());
        let font = crate::choice::FontField::new(options["fontFamily"].as_str().unwrap_or("Manrope"));
        add_field(form, "Document font", font.widget());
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
        let font = Some(self.font.family()).filter(|family| !family.is_empty());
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
) -> crate::slider::Slider {
    let control = crate::slider::Slider::with_range(range.0, range.1, range.2);
    control.set_value(value);
    control.update_property(&[gtk::accessible::Property::Label(label)]);
    let row = control.labelled(digits.max(0) as usize, "");
    row.set_width_request(305);
    add_field(form, label, &row);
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
    pub(super) fn choose_export(self: &Rc<Self>) {
        self.choose_export_as(false);
    }

    /// The export dialog; `sharing` matches Qt's "Share note": a portable
    /// single-file copy by default.
    pub(super) fn choose_export_as(self: &Rc<Self>, sharing: bool) {
        if self.exporting.get() || self.export_dialog_open.get() {
            return;
        }
        let Some(host) = self.host() else { return };
        let options = std::fs::read(options_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let form = gtk::Box::new(gtk::Orientation::Vertical, 7);
        let controls = PdfControls::new(&form, &options);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&form)
            .max_content_height((host.root.height() - 190).clamp(220, 585))
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.add_css_class("appearance-content");
        let format = crate::choice::ChoiceField::from_strings(&Output::OPTIONS.map(|(name, _)| name));
        add_field(&body, "Format", format.widget());
        if sharing {
            glib::idle_add_local_once({
                let format = format.clone();
                move || format.set_selected(1)
            });
        }
        let description = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .build();
        body.append(&description);
        body.append(&scroll);
        let pdf_controls = scroll.downgrade();
        let note_format = description.downgrade();
        format.connect_selected_notify(move |format| {
            if let (Some(pdf), Some(description)) = (pdf_controls.upgrade(), note_format.upgrade())
            {
                let hint = match format.selected() {
                    1 => "Editable Markdown and images in one .smd file.",
                    2 => "Editable Markdown and an accompanying assets folder.",
                    3 => "Markdown, images, and SVG diagrams in one archive.",
                    _ => "",
                };
                description.set_text(hint);
                description.set_visible(!hint.is_empty());
                pdf.set_visible(hint.is_empty());
            }
        });
        let next = gtk::Button::with_label(if sharing { "Prepare share copy" } else { "Choose destination" });
        next.add_css_class("pill");
        next.add_css_class("suggested-action");
        body.append(&next);
        let weak = Rc::downgrade(self);
        self.export_dialog_open.set(true);
        let closed = chrome::dialog(
            &host.root,
            if sharing { "Share note" } else { "Export note" },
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
                let (_, output) = Output::OPTIONS[format.selected().min(3) as usize];
                let options = controls.options();
                closed();
                if matches!(output, Output::Pdf) {
                    if engine_path().is_none() {
                        document.notify("The native PDF engine is unavailable.");
                        return;
                    }
                    if let Err(error) = save_options(&options) {
                        document.notify(&format!("Could not save PDF settings. {error}"));
                    }
                }
                document.pick_export_destination(output, options);
            }
        });
    }

    fn pick_export_destination(self: &Rc<Self>, kind: Output, options: serde_json::Value) {
        let Some(host) = self.host() else { return };
        let extension = kind.extension();
        let filter = gtk::FileFilter::new();
        filter.add_suffix(extension);
        let dialog = gtk::FileDialog::builder()
            .title("Export note")
            .modal(true)
            .accept_label("Export")
            .default_filter(&filter)
            .build();
        let basename = self.file.basename().unwrap_or_default();
        let stem = basename.file_stem().unwrap_or_else(|| OsStr::new("Note"));
        let suffix = if basename
            .extension()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(extension))
        {
            " (export)"
        } else {
            ""
        };
        let name = format!("{}{suffix}.{extension}", stem.to_string_lossy());
        dialog.set_initial_name(Some(&name));
        if let Some(parent) = self.file.parent() {
            dialog.set_initial_folder(Some(&parent));
        }
        let weak = Rc::downgrade(self);
        self.export_dialog_open.set(true);
        dialog.save(Some(&host.window), gio::Cancellable::NONE, move |result| {
            if let Some(document) = weak.upgrade() {
                document.export_dialog_open.set(false);
                if let Ok(file) = result {
                    let Some(output) = file.path() else {
                        document.notify("Choose a local folder for the export.");
                        return;
                    };
                    if !output
                        .extension()
                        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(extension))
                    {
                        document.notify(&format!("Choose a filename ending in .{extension}."));
                        return;
                    }
                    if document.file.equal(&file) {
                        document.notify("Choose a different path to preserve the original note.");
                        return;
                    }
                    match kind {
                        Output::Pdf => {
                            if let Some(engine) = engine_path() {
                                document.export_pdf(&engine, &output, options);
                            }
                        }
                        Output::Note(kind) => document.export_note(output, kind),
                    }
                }
            }
        });
    }

    fn export_note(self: &Rc<Self>, output: std::path::PathBuf, kind: bundle::Export) {
        let Some(host) = self.host() else { return };
        let Some(source) = self.file.path() else {
            self.notify("Open the note from a local folder before exporting.");
            return;
        };
        if self.exporting.replace(true) {
            return;
        }
        let text = self.text().to_string();
        let format = self.format.clone();
        let name = output
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let dismiss = chrome::toast(&host.root, "Exporting note…", None::<(&str, fn())>);
        let weak = Rc::downgrade(self);
        gtk::glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(move || bundle::write(&output, &source, text, format, kind))
                    .await;
            dismiss();
            if let Some(document) = weak.upgrade() {
                document.exporting.set(false);
                match result {
                    Ok(Ok(())) => document.notify(&format!("Exported {name}")),
                    Ok(Err(error)) => {
                        document.notify(&format!("Could not export the note. {error}"))
                    }
                    Err(_) => document.notify("Could not export the note."),
                }
            }
        });
    }

    fn export_pdf(self: &Rc<Self>, engine: &Path, output: &Path, options: serde_json::Value) {
        let Some(host) = self.host() else { return };
        let name = output.file_name().unwrap_or_default().to_string_lossy();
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
            &host.root,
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
