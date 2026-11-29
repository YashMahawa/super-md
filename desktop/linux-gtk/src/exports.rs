use crate::{chrome, engine_path, DocumentWindow};
use gtk::gio;
use gtk::prelude::*;
use std::cell::Cell;
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;

impl DocumentWindow {
    pub(super) fn choose_pdf(self: &Rc<Self>) {
        if self.exporting.get() || self.export_dialog_open.get() {
            return;
        }
        let Some(engine) = engine_path() else {
            self.notify("The native PDF engine is unavailable.");
            return;
        };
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
        self.export_dialog_open.set(true);
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let Some(document) = weak.upgrade() {
                document.export_dialog_open.set(false);
                if let Ok(file) = result {
                    if let Some(output) = file.path() {
                        document.export_pdf(&engine, &output);
                    } else {
                        document.notify("Choose a local folder for the PDF.");
                    }
                }
            }
        });
    }

    fn export_pdf(self: &Rc<Self>, engine: &Path, output: &Path) {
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
        let input = serde_json::json!({ "content": self.text().as_str() }).to_string();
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
