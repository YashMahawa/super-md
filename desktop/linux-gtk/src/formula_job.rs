use gtk::{gio, glib};
use smd_document::{FormulaImage, MathSnippet};
use std::{ffi::OsStr, path::Path, time::Duration};

pub(super) fn start(
    engine: &Path,
    formulas: &[MathSnippet],
    completed: impl FnOnce(Option<Vec<Option<FormulaImage>>>) + 'static,
) -> Option<gio::Subprocess> {
    let job = serde_json::to_string(formulas).ok().and_then(|input| {
        let worker = gio::Subprocess::newv(
            &[
                engine.as_os_str(),
                OsStr::new("formula-images-partial-json"),
            ],
            gio::SubprocessFlags::STDIN_PIPE
                | gio::SubprocessFlags::STDOUT_PIPE
                | gio::SubprocessFlags::STDERR_SILENCE,
        )
        .ok()?;
        Some((input, worker))
    });
    let Some((input, worker)) = job else {
        glib::idle_add_local_once(move || completed(None));
        return None;
    };
    let watchdog = worker.clone();
    let timeout =
        glib::timeout_add_local_once(Duration::from_secs(10), move || watchdog.force_exit());
    let process = worker.clone();
    worker.communicate_utf8_async(Some(input), gio::Cancellable::NONE, move |result| {
        if let Some(source) = glib::MainContext::default().find_source_by_id(&timeout) {
            source.destroy();
        }
        let images = process.is_successful().then_some(()).and_then(|_| {
            let (output, _) = result.ok()?;
            serde_json::from_str(output.as_deref()?).ok()
        });
        completed(images);
    });
    Some(worker)
}
