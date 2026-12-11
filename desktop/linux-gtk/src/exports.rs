use crate::{bundle, chrome, engine_path, DocumentWindow};
use crate::i18n::{n_, tr};
use gtk::prelude::*;
use gtk::gio;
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
    (n_("Letter"), "letter"),
    (n_("Legal"), "legal"),
    (n_("Tabloid"), "tabloid"),
    (n_("Executive"), "executive"),
];

#[derive(Clone, Copy)]
enum Output {
    Pdf,
    Note(bundle::Export),
}

impl Output {
    const OPTIONS: [(&'static str, Self); 4] = [
        ("PDF", Self::Pdf),
        (n_("Portable Reze"), Self::Note(bundle::Export::Portable)),
        ("Markdown", Self::Note(bundle::Export::Markdown)),
        (n_("Markdown ZIP"), Self::Note(bundle::Export::Archive)),
    ];

    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Note(bundle::Export::Portable) => "reze",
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
        let page = card(form, tr("Page"));
        let paper = crate::choice::ChoiceField::from_strings(&PAPER.map(|(name, _)| tr(name)));
        let code = options["pageSize"].as_str().unwrap_or("a4");
        paper.set_selected(PAPER.iter().position(|(_, key)| *key == code).unwrap_or(1) as u32);
        add_field(&page, tr("Page size"), paper.widget());
        let margin = slider(&page, tr("Margins"), " mm", (4.0, 60.0, 1.0), options["margin"].as_f64().unwrap_or(14.0), 0);
        let text_card = card(form, tr("Text"));
        let font = crate::choice::FontField::new(options["fontFamily"].as_str().unwrap_or("Manrope"));
        add_field(&text_card, tr("Document font"), font.widget());
        let text = slider(&text_card, tr("Text size"), " pt", (5.0, 24.0, 0.5), options["fontSize"].as_f64().unwrap_or(10.5), 1);
        let line = slider(&text_card, tr("Line spacing"), "×", (0.9, 2.2, 0.05), options["lineHeight"].as_f64().unwrap_or(1.5), 2);
        let paragraph = slider(
            &text_card,
            tr("Paragraph spacing"),
            " em",
            (0.0, 3.0, 0.1),
            options["paragraphSpacing"].as_f64().unwrap_or(0.65),
            2,
        );
        let extras = card(form, tr("Extras"));
        let page_numbers = gtk::Switch::builder()
            .active(options["pageNumbers"].as_bool().unwrap_or(true))
            .valign(gtk::Align::Center)
            .build();
        add_switch(&extras, tr("Page numbers"), tr("Centred in the footer of every page."), &page_numbers);
        let themed = gtk::Switch::builder()
            .active(options["themed"].as_bool().unwrap_or(false))
            .valign(gtk::Align::Center)
            .build();
        add_switch(&extras, tr("Light Material theme"), tr("Page, code and callouts tinted with the theme accent instead of plain white."), &themed);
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
            "themeAccent": pdf_accent(),
        })
    }
}

/// The app's accent for the light Material PDF theme. A dark theme's pale
/// accent is deepened, so the paper reads as an accent-tinted light page.
fn pdf_accent() -> String {
    let primary = crate::appearance::Skin::role("primary");
    let (r, g, b) = (primary.red(), primary.green(), primary.blue());
    let lightness = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let scale = if lightness > 0.45 { 0.45 / lightness } else { 1.0 };
    let byte = |value: f32| ((value * scale).clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// A titled group of export options (an M3 filled card).
fn card(form: &gtk::Box, title: &str) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("export-card");
    card.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["export-card-title"]).build());
    form.append(&card);
    card
}

fn add_field(form: &gtk::Box, label: &str, field: &impl IsA<gtk::Widget>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.add_css_class("export-row");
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

fn add_switch(form: &gtk::Box, label: &str, detail: &str, switch: &gtk::Switch) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.add_css_class("export-row");
    row.add_css_class("export-switch-row");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    text.append(&gtk::Label::builder().label(label).xalign(0.0).build());
    text.append(&gtk::Label::builder().label(detail).xalign(0.0).wrap(true).css_classes(["export-detail"]).build());
    switch.update_property(&[gtk::accessible::Property::Label(label)]);
    row.append(&text);
    row.append(switch);
    // The whole row toggles, as an M3 list item with a trailing switch.
    let click = gtk::GestureClick::new();
    let target = switch.downgrade();
    click.connect_released(move |gesture, _, x, y| {
        let Some(switch) = target.upgrade() else { return };
        let row = gesture.widget();
        if let Some(row) = row {
            if let Some(point) = row.compute_point(&switch, &gtk::graphene::Point::new(x as f32, y as f32)) {
                if switch.contains(f64::from(point.x()), f64::from(point.y())) {
                    return;
                }
            }
        }
        switch.set_active(!switch.is_active());
    });
    row.add_controller(click);
    form.append(&row);
}

/// Label and value on one line, the expressive slider full width below.
fn slider(
    form: &gtk::Box,
    label: &str,
    suffix: &'static str,
    range: (f64, f64, f64),
    value: f64,
    digits: usize,
) -> crate::slider::Slider {
    let control = crate::slider::Slider::with_range(range.0, range.1, range.2);
    control.set_value(value);
    control.set_hexpand(true);
    control.update_property(&[gtk::accessible::Property::Label(label)]);
    let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
    row.add_css_class("export-row");
    row.add_css_class("export-slider-row");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.append(&gtk::Label::builder().label(label).hexpand(true).xalign(0.0).build());
    let shown = gtk::Label::builder().css_classes(["export-value", "numeric"]).build();
    let format = move |value: f64| format!("{value:.digits$}{suffix}");
    shown.set_label(&format(value));
    let target = shown.downgrade();
    control.connect_value_changed(move |slider| {
        if let Some(label) = target.upgrade() {
            label.set_label(&format(slider.value()));
        }
    });
    header.append(&shown);
    row.append(&header);
    row.append(&control);
    form.append(&row);
    control
}

fn options_path() -> std::path::PathBuf {
    crate::app_dirs::config().join("native-gtk-pdf.json")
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
        let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let controls = PdfControls::new(&form, &options);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&form)
            .max_content_height((host.root.height() - 300).clamp(220, 560))
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
        body.add_css_class("export-dialog");
        // Format: an M3 connected button group with icons.
        let formats = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        formats.add_css_class("export-formats");
        formats.set_homogeneous(true);
        let chosen = Rc::new(Cell::new(if sharing { 1usize } else { 0 }));
        let mut group: Option<gtk::ToggleButton> = None;
        let mut buttons = Vec::new();
        for (index, (label, icon)) in [
            ("PDF", "smd-file-symbolic"),
            (tr("Portable"), "smd-share-symbolic"),
            ("Markdown", "smd-file-symbolic"),
            ("ZIP", "smd-folder-symbolic"),
        ]
        .into_iter()
        .enumerate()
        {
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.set_halign(gtk::Align::Center);
            content.append(&gtk::Image::from_icon_name(icon));
            content.append(&gtk::Label::new(Some(label)));
            let button = gtk::ToggleButton::builder().child(&content).build();
            crate::glass::tip(&button, tr(Output::OPTIONS[index].0));
            button.set_group(group.as_ref());
            group.get_or_insert_with(|| button.clone());
            buttons.push(button.clone());
            formats.append(&button);
        }
        body.append(&formats);
        let description = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["export-detail"])
            .build();
        body.append(&description);
        body.append(&scroll);
        let next = gtk::Button::new();
        next.add_css_class("pill");
        next.add_css_class("suggested-action");
        next.add_css_class("export-primary");
        let cancel = gtk::Button::with_label(tr("Cancel"));
        cancel.add_css_class("settings-text-button");
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_halign(gtk::Align::End);
        actions.add_css_class("export-actions");
        actions.append(&cancel);
        actions.append(&next);
        body.append(&actions);
        let show = {
            let (pdf, description, next) = (scroll.downgrade(), description.downgrade(), next.downgrade());
            move |index: usize| {
                let (Some(pdf), Some(description), Some(next)) = (pdf.upgrade(), description.upgrade(), next.upgrade()) else {
                    return;
                };
                let (hint, action) = match index {
                    1 => (tr("Editable Markdown and its images in one .smd file."), if sharing { tr("Prepare share copy") } else { tr("Export Reze…") }),
                    2 => (tr("Editable Markdown with an accompanying assets folder."), tr("Export Markdown…")),
                    3 => (tr("Markdown, images and SVG diagrams in one archive."), tr("Export ZIP…")),
                    _ => (tr("A print-ready PDF with vector maths and diagrams."), tr("Export PDF…")),
                };
                description.set_text(hint);
                pdf.set_visible(index == 0);
                next.set_label(action);
            }
        };
        show(chosen.get());
        buttons[chosen.get()].set_active(true);
        for (index, button) in buttons.iter().enumerate() {
            let (chosen, show) = (chosen.clone(), show.clone());
            button.connect_toggled(move |button| {
                if button.is_active() {
                    chosen.set(index);
                    show(index);
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.export_dialog_open.set(true);
        let closed = chrome::dialog(
            &host.root,
            if sharing { tr("Share note") } else { tr("Export note") },
            &body,
            chrome::DialogSize::Centered(640),
            move || {
                if let Some(document) = weak.upgrade() {
                    document.export_dialog_open.set(false);
                }
            },
        );
        let dismiss = closed.clone();
        cancel.connect_clicked(move |_| dismiss());
        let weak = Rc::downgrade(self);
        next.connect_clicked(move |_| {
            if let Some(document) = weak.upgrade() {
                let (_, output) = Output::OPTIONS[chosen.get().min(3)];
                let options = controls.options();
                closed();
                if matches!(output, Output::Pdf) {
                    if engine_path().is_none() {
                        document.notify(tr("The native PDF engine is unavailable."));
                        return;
                    }
                    if let Err(error) = save_options(&options) {
                        document.notify(&trf!("Could not save PDF settings. {error}", error = error));
                    }
                    document.review_before_pdf(options);
                    return;
                }
                document.pick_export_destination(output, options);
            }
        });
    }

    /// The LaTeX review's safe repairs, offered before a PDF is typeset:
    /// broken delimiters otherwise print as raw TeX or fail the export.
    fn review_before_pdf(self: &Rc<Self>, options: serde_json::Value) {
        let Some(host) = self.host() else { return };
        let text = self.source_text();
        let repairs = smd_document::repair::suggest_repairs(&text);
        if repairs.is_empty() {
            self.pick_export_destination(Output::Pdf, options);
            return;
        }
        let count = repairs.len();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 20);
        body.add_css_class("prompt-content");
        body.append(
            &gtk::Label::builder()
                .label(tr("Some formulas may print as raw TeX. Repair them before exporting, or export the note as it is."))
                .xalign(0.0)
                .wrap(true)
                .max_width_chars(44)
                .build(),
        );
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Cancel"));
        cancel.add_css_class("settings-text-button");
        let anyway = gtk::Button::with_label(tr("Export anyway"));
        anyway.add_css_class("pill");
        let repair = gtk::Button::with_label(tr("Repair & Export"));
        repair.add_css_class("pill");
        repair.add_css_class("suggested-action");
        actions.append(&cancel);
        actions.append(&anyway);
        actions.append(&repair);
        body.append(&actions);
        let title = if count == 1 { tr("1 LaTeX issue found").to_owned() } else { trf!("{count} LaTeX issues found", count = count) };
        let close = chrome::dialog(&host.root, &title, &body, chrome::DialogSize::Centered(490), || {});
        let dismiss = close.clone();
        cancel.connect_clicked(move |_| dismiss());
        let options = Rc::new(std::cell::RefCell::new(Some(options)));
        let (weak, dismiss, chosen) = (Rc::downgrade(self), close.clone(), options.clone());
        anyway.connect_clicked(move |_| {
            dismiss();
            if let (Some(document), Some(options)) = (weak.upgrade(), chosen.borrow_mut().take()) {
                document.pick_export_destination(Output::Pdf, options);
            }
        });
        let weak = Rc::downgrade(self);
        repair.connect_clicked(move |_| {
            close();
            let (Some(document), Some(options)) = (weak.upgrade(), options.borrow_mut().take()) else { return };
            // The dialog is modal, so the note cannot have changed since.
            if document.source_text() == text {
                let all: Vec<&smd_document::repair::Repair> = repairs.iter().collect();
                crate::repair_panel::apply(&document.source_buffer(), &text, &all);
                document.refresh_reader();
            }
            document.pick_export_destination(Output::Pdf, options);
        });
        anyway.grab_focus();
    }

    fn pick_export_destination(self: &Rc<Self>, kind: Output, options: serde_json::Value) {
        let Some(host) = self.host() else { return };
        let extension = kind.extension();
        let filter = gtk::FileFilter::new();
        filter.add_suffix(extension);
        let dialog = gtk::FileDialog::builder()
            .title(tr("Export note"))
            .modal(true)
            .accept_label(tr("Export"))
            .default_filter(&filter)
            .build();
        let basename = self.file.basename().unwrap_or_default();
        let stem = basename.file_stem().unwrap_or_else(|| OsStr::new(tr("Note")));
        let suffix = if basename
            .extension()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(extension))
        {
            tr(" (export)")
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
                        document.notify(tr("Choose a local folder for the export."));
                        return;
                    };
                    if !output
                        .extension()
                        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(extension))
                    {
                        document.notify(&trf!("Choose a filename ending in .{extension}.", extension = extension));
                        return;
                    }
                    if document.file.equal(&file) {
                        document.notify(tr("Choose a different path to preserve the original note."));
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
            self.notify(tr("Open the note from a local folder before exporting."));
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
        let dismiss = chrome::toast(&host.root, tr("Exporting note…"), None::<(&str, fn())>);
        let weak = Rc::downgrade(self);
        gtk::glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(move || bundle::write(&output, &source, text, format, kind))
                    .await;
            dismiss();
            if let Some(document) = weak.upgrade() {
                document.exporting.set(false);
                match result {
                    Ok(Ok(())) => document.notify(&trf!("Exported {name}", name = name)),
                    Ok(Err(error)) => {
                        document.notify(&trf!("Could not export the note. {error}", error = error))
                    }
                    Err(_) => document.notify(tr("Could not export the note.")),
                }
            }
        });
    }

    fn export_pdf(self: &Rc<Self>, engine: &Path, output: &Path, options: serde_json::Value) {
        let Some(host) = self.host() else { return };
        let name = output.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if self.file.equal(&gio::File::for_path(output)) || self.exporting.replace(true) {
            return;
        }
        let cancelled = Rc::new(Cell::new(false));
        let worker = Rc::new(std::cell::RefCell::new(None::<gio::Subprocess>));
        let dismiss = chrome::toast(
            &host.root,
            tr("Typesetting PDF…"),
            Some((tr("Cancel"), {
                let (cancelled, worker) = (cancelled.clone(), worker.clone());
                move || {
                    cancelled.set(true);
                    if let Some(process) = worker.borrow().as_ref() {
                        process.force_exit();
                    }
                }
            })),
        );
        // Every picture the note shows goes with it: in the bundle, beside
        // the note (plain Markdown too), inline, or on the web.
        let (text, file, format) = (self.text().to_string(), self.file.clone(), self.format.clone());
        let (engine, output) = (engine.to_path_buf(), output.to_path_buf());
        let weak = Rc::downgrade(self);
        gtk::glib::spawn_future_local(async move {
            let prepared = gio::spawn_blocking(move || crate::bundle::pdf_input(text, &file, format))
                .await
                .unwrap_or_else(|_| Err(tr("Could not export the PDF.").into()));
            let Some(document) = weak.upgrade() else { return };
            let finish = |document: &Rc<Self>, outcome: Result<(), String>| {
                dismiss();
                document.exporting.set(false);
                match outcome {
                    Ok(()) => document.notify(&trf!("Exported {name}", name = name)),
                    Err(_) if cancelled.get() => document.notify(tr("PDF export canceled.")),
                    Err(reason) => document.export_failed(&reason),
                }
            };
            if cancelled.get() {
                return finish(&document, Err(String::new()));
            }
            let bundle = match prepared {
                Ok(bundle) => bundle,
                Err(reason) => return finish(&document, Err(reason)),
            };
            let assets: std::collections::HashMap<_, _> = bundle
                .assets
                .iter()
                .filter_map(|(key, data)| data.split_once(',').map(|(_, base64)| (key, base64)))
                .collect();
            let input =
                serde_json::json!({ "content": bundle.markdown, "assets": assets, "options": options }).to_string();
            drop(bundle);
            let Ok(process) = gio::Subprocess::newv(
                &[engine.as_os_str(), OsStr::new("export-json"), output.as_os_str()],
                gio::SubprocessFlags::STDIN_PIPE
                    | gio::SubprocessFlags::STDOUT_SILENCE
                    | gio::SubprocessFlags::STDERR_PIPE,
            ) else {
                return finish(&document, Err(tr("Could not start the PDF export.").into()));
            };
            worker.replace(Some(process.clone()));
            let result = process.communicate_utf8_future(Some(input)).await;
            let outcome = match &result {
                Ok(_) if process.is_successful() => Ok(()),
                Ok((_, stderr)) => Err(failure_reason(stderr.as_deref().unwrap_or_default())),
                Err(error) => Err(failure_reason(&error.to_string())),
            };
            finish(&document, outcome);
        });
    }

    /// "Could not export the PDF." with the engine's first real diagnostic
    /// one click away.
    fn export_failed(self: &Rc<Self>, reason: &str) {
        let Some(host) = self.host() else { return };
        if reason.is_empty() {
            self.notify(tr("Could not export the PDF."));
            return;
        }
        let root = host.root.clone();
        let reason = reason.to_owned();
        let close = Rc::new(std::cell::RefCell::new(None::<chrome::Close>));
        let hide = close.clone();
        let dismiss = chrome::toast(
            &host.root,
            tr("Could not export the PDF."),
            Some((tr("Show details"), move || {
                if let Some(close) = hide.borrow_mut().take() {
                    close();
                }
                let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
                body.add_css_class("prompt-content");
                body.append(
                    &gtk::Label::builder()
                        .label(&reason)
                        .xalign(0.0)
                        .wrap(true)
                        .wrap_mode(gtk::pango::WrapMode::WordChar)
                        .selectable(true)
                        .css_classes(["repair-code"])
                        .build(),
                );
                let done = gtk::Button::with_label(tr("Close"));
                done.add_css_class("pill");
                done.set_halign(gtk::Align::End);
                body.append(&done);
                let shut = chrome::dialog(&root, tr("PDF export failed"), &body, chrome::DialogSize::Centered(560), || {});
                done.connect_clicked(move |_| shut());
            })),
        );
        *close.borrow_mut() = Some(dismiss.clone());
        // Toasts with an action stay until used; this one still times out.
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(12), move || dismiss());
    }
}

/// The first diagnostic line the engine printed, without debug noise.
fn failure_reason(stderr: &str) -> String {
    let line = stderr.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let line = line.strip_prefix("Error: ").unwrap_or(line);
    line.chars().take(1200).collect()
}
