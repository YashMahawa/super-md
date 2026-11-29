use crate::{document_toast, engine_path, DocumentWindow};
use adw::prelude::*;
use gtk::gio;
use std::cell::Cell;
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;

impl DocumentWindow {
    pub(super) fn choose_pdf(self: &Rc<Self>) {
        if self.exporting.get() || self.export_dialog.borrow().is_some() {
            return;
        }
        let Some(engine) = engine_path() else {
            self.notify("The native PDF engine is unavailable.");
            return;
        };
        let dialog = gtk::FileChooserNative::builder()
            .title("Export PDF")
            .transient_for(&self.window)
            .action(gtk::FileChooserAction::Save)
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
        dialog.set_current_name(&name);
        if let Some(parent) = self.file.parent() {
            let _ = dialog.set_current_folder(Some(&parent));
        }
        let weak = Rc::downgrade(self);
        dialog.connect_response(move |dialog, response| {
            if let Some(document) = weak.upgrade() {
                document.export_dialog.take();
                if response == gtk::ResponseType::Accept {
                    if let Some(output) = dialog.file().and_then(|file| file.path()) {
                        document.export_pdf(&engine, &output);
                    } else {
                        document.notify("Choose a local folder for the PDF.");
                    }
                }
            }
            dialog.destroy();
        });
        self.export_dialog.replace(Some(dialog.clone()));
        dialog.show();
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
        let toast = document_toast("Typesetting PDF…");
        toast.set_button_label(Some("Cancel"));
        toast.set_timeout(0);
        let cancelled = Rc::new(Cell::new(false));
        let cancel = cancelled.clone();
        let worker = process.clone();
        toast.connect_button_clicked(move |_| {
            cancel.set(true);
            worker.force_exit();
        });
        self.toasts.add_toast(toast.clone());
        let finished = process.clone();
        let weak = Rc::downgrade(self);
        let success = format!("Exported {name}");
        process.communicate_utf8_async(Some(input), gio::Cancellable::NONE, move |result| {
            toast.dismiss();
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
