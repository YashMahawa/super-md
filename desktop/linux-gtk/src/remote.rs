//! Small HTTPS downloads (YouTube titles and thumbnails) without an HTTP
//! stack in the app: `curl` runs in a subprocess with a short timeout and a
//! size cap, so nothing blocks the UI and offline simply returns `None`.
use gtk::{gio, glib};
use std::path::PathBuf;

/// The body of `url`, at most `limit` bytes, or `None` on any failure.
pub(super) async fn fetch(url: &str, limit: usize) -> Option<Vec<u8>> {
    if !url.starts_with("https://") || url.chars().any(char::is_control) {
        return None;
    }
    let size = limit.to_string();
    let process = gio::Subprocess::newv(
        &[
            "curl".as_ref(),
            "--silent".as_ref(),
            "--fail".as_ref(),
            "--location".as_ref(),
            "--proto".as_ref(),
            "=https".as_ref(),
            "--max-time".as_ref(),
            "10".as_ref(),
            "--max-filesize".as_ref(),
            size.as_str().as_ref(),
            "--".as_ref(),
            url.as_ref(),
        ],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .ok()?;
    let (stdout, _) = process.communicate_future(None).await.ok()?;
    if !process.is_successful() {
        return None;
    }
    let bytes = stdout?.to_vec();
    (!bytes.is_empty() && bytes.len() <= limit).then_some(bytes)
}

/// `~/.cache/super-md/<folder>`, created on demand.
pub(super) fn cache_dir(folder: &str) -> PathBuf {
    glib::user_cache_dir().join("super-md").join(folder)
}
