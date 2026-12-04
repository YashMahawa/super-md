//! Settings > Storage and Settings > Updates, as in the Qt app.
//!
//! Storage is a bounded, read-only inventory of the folders this edition
//! owns; only regenerable caches can be cleared. Updates checks the latest
//! published release and opens its page; it never downloads or installs.

use gtk::prelude::*;
use crate::i18n::{n_, tr};
use gtk::{gio, glib};
use std::path::PathBuf;
use std::rc::Rc;

const RELEASES: &str = "https://github.com/YashMahawa/super-md/releases/latest";
const LATEST_API: &str = "https://api.github.com/repos/YashMahawa/super-md/releases/latest";
const MAX_ENTRIES: usize = 20_000;
const MAX_DEPTH: usize = 6;

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Protected,
    Clearable,
}

struct Category {
    label: &'static str,
    class: Class,
    paths: Vec<PathBuf>,
}

fn categories() -> Vec<Category> {
    let config = glib::user_config_dir().join("super-md");
    let settings = [
        "native-gtk.ini",
        "native-gtk-theme.json",
        "native-gtk-pdf.json",
        "native-gtk-recent.json",
        "native-gtk-session.json",
        "native-gtk-positions.json",
    ];
    vec![
        Category {
            label: n_("Settings and session"),
            class: Class::Protected,
            paths: settings.iter().map(|name| config.join(name)).collect(),
        },
        Category {
            label: n_("Fonts"),
            class: Class::Protected,
            paths: vec![glib::user_data_dir().join("SuperMD/super-md/qt-studio/fonts")],
        },
        Category {
            label: n_("AI agent sessions"),
            class: Class::Protected,
            paths: vec![glib::user_data_dir().join("SuperMD/super-md/qt-studio/agent-sessions")],
        },
        Category {
            label: n_("Background artwork cache"),
            class: Class::Clearable,
            paths: vec![glib::user_cache_dir().join("super-md/native-gtk-artwork")],
        },
    ]
}

/// Bytes and regular files under `paths`, never following links; `false`
/// when the scan was bounded or something could not be read.
fn measure(paths: &[PathBuf], budget: &mut usize) -> (u64, u64, bool) {
    let (mut bytes, mut files, mut complete) = (0u64, 0u64, true);
    let mut stack: Vec<(PathBuf, usize)> = paths.iter().map(|path| (path.clone(), 0)).collect();
    while let Some((path, depth)) = stack.pop() {
        if *budget == 0 {
            return (bytes, files, false);
        }
        *budget -= 1;
        let Ok(info) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if info.is_file() {
            bytes += info.len();
            files += 1;
        } else if info.is_dir() {
            if depth >= MAX_DEPTH {
                complete = false;
                continue;
            }
            match std::fs::read_dir(&path) {
                Ok(entries) => stack.extend(entries.flatten().map(|entry| (entry.path(), depth + 1))),
                Err(_) => complete = false,
            }
        }
    }
    (bytes, files, complete)
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = [n_("B"), n_("KB"), n_("MB"), n_("GB")];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} {}", tr(UNITS[0])) } else { format!("{value:.1} {}", tr(UNITS[unit])) }
}

/// Remove a clearable cache folder's contents, refusing anything that is
/// not a real directory inside the user cache.
fn clear(paths: &[PathBuf]) -> std::io::Result<()> {
    let cache = glib::user_cache_dir();
    for path in paths {
        let Ok(info) = std::fs::symlink_metadata(path) else { continue };
        if !info.is_dir() || !path.starts_with(&cache) {
            continue;
        }
        std::fs::remove_dir_all(path)?;
    }
    Ok(())
}

pub(super) fn storage_page() -> gtk::Widget {
    let section = crate::settings::section();
    section.append(&crate::settings::heading(tr("App storage")));
    section.append(&crate::settings::note(tr(
        "Inspect the data this app keeps. Notes, settings, fonts and agent sessions are protected; only regenerable caches can be cleared.",
    )));
    let inspect = gtk::Button::with_label(tr("Inspect app storage"));
    inspect.add_css_class("pill");
    inspect.set_halign(gtk::Align::Start);
    section.append(&inspect);
    let status = crate::settings::note(tr("No inventory has been run."));
    section.append(&status);
    let list = crate::settings::card();
    list.set_visible(false);
    section.append(&list);
    let list_ref = list.clone();
    let status_ref = status.clone();
    let rerun: Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let again = rerun.clone();
    let scan: Rc<dyn Fn()> = Rc::new(move || {
        let (list, status, again) = (list_ref.clone(), status_ref.clone(), again.clone());
        status.set_label(tr("Scanning app-owned storage…"));
        glib::spawn_future_local(async move {
            let report = gio::spawn_blocking(|| {
                let mut budget = MAX_ENTRIES;
                let mut complete = true;
                let rows: Vec<_> = categories()
                    .into_iter()
                    .map(|category| {
                        let (bytes, files, whole) = measure(&category.paths, &mut budget);
                        complete &= whole;
                        (category, bytes, files)
                    })
                    .collect();
                (rows, complete, MAX_ENTRIES - budget)
            })
            .await;
            let Ok((rows, complete, scanned)) = report else {
                status.set_label(tr("The inventory could not be completed."));
                return;
            };
            status.set_label(&if complete {
                trf!("Inventory complete · {scanned} entries checked", scanned = scanned)
            } else {
                tr("Partial inventory · some entries could not be checked or the scan was bounded").to_owned()
            });
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            for (category, bytes, files) in rows {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                row.add_css_class("appearance-row");
                row.append(
                    &gtk::Label::builder()
                        .label(tr(category.label))
                        .xalign(0.0)
                        .hexpand(true)
                        .css_classes(["settings-strong"])
                        .build(),
                );
                row.append(&crate::settings::note(match category.class {
                    Class::Protected => tr("Protected"),
                    Class::Clearable => tr("Clearable"),
                }));
                let count = if files == 1 { tr("1 file").to_owned() } else { trf!("{count} files", count = files) };
                let size = crate::settings::note(&format!("{} · {count}", format_bytes(bytes)));
                size.set_wrap(false);
                row.append(&size);
                if category.class == Class::Clearable {
                    let button = gtk::Button::with_label(tr("Clear"));
                    button.add_css_class("pill");
                    button.set_sensitive(files > 0);
                    let paths = category.paths.clone();
                    let armed = std::cell::Cell::new(false);
                    let (status, again) = (status.clone(), again.clone());
                    button.connect_clicked(move |button| {
                        // A second press confirms, as Qt's confirmation does.
                        if !armed.replace(true) {
                            button.set_label(tr("Confirm clear"));
                            return;
                        }
                        match clear(&paths) {
                            Ok(()) => {
                                status.set_label(tr("Cleared. The cache is rebuilt when needed."));
                                if let Some(scan) = again.borrow().clone() {
                                    scan();
                                }
                            }
                            Err(error) => status.set_label(&trf!("Could not clear it: {error}", error = error)),
                        }
                    });
                    row.append(&button);
                }
                list.append(&row);
            }
            list.set_visible(true);
        });
    });
    *rerun.borrow_mut() = Some(scan.clone());
    inspect.connect_clicked(move |_| scan());
    section.upcast()
}

/// "v0.6.35" or "0.6.35" as numbers.
fn version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().trim_start_matches('v').split('.').map(|part| part.parse::<u32>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The newest release's version when it is newer than this build.
fn newer(release: &serde_json::Value, current: &str) -> Result<Option<String>, String> {
    if release.get("draft").and_then(|v| v.as_bool()) == Some(true)
        || release.get("prerelease").and_then(|v| v.as_bool()) == Some(true)
    {
        return Ok(None);
    }
    let tag = release.get("tag_name").and_then(|tag| tag.as_str()).ok_or(tr("The release has no version."))?;
    let (latest, here) = (version(tag).ok_or(tr("The release version is not valid."))?, version(current).ok_or(tr("This build's version is not valid."))?);
    Ok((latest > here).then(|| tag.trim_start_matches('v').to_owned()))
}

fn open_releases(widget: &impl IsA<gtk::Widget>) {
    let window = widget.root().and_downcast::<gtk::Window>();
    gtk::UriLauncher::new(RELEASES).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
}

pub(super) fn updates_page() -> gtk::Widget {
    let section = crate::settings::section();
    section.append(&crate::settings::heading(tr("Updates")));
    section.append(&crate::settings::note(&trf!(
        "Super MD {version} (native GTK). Checking asks GitHub for the latest published release; nothing is downloaded or installed.",
        version = env!("CARGO_PKG_VERSION")
    )));
    let status = crate::settings::note("");
    status.set_visible(false);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let check = gtk::Button::with_label(tr("Check for updates"));
    check.add_css_class("pill");
    let open = gtk::Button::with_label(tr("Open latest release on GitHub"));
    open.add_css_class("pill");
    open.connect_clicked(|button| open_releases(button));
    buttons.append(&check);
    buttons.append(&open);
    section.append(&buttons);
    section.append(&status);
    check.connect_clicked(move |button| {
        button.set_sensitive(false);
        button.set_label(tr("Checking…"));
        status.set_visible(true);
        status.set_label(tr("Asking GitHub for the latest release…"));
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE);
        let argv = [
            "curl", "--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--max-time", "30",
            "--max-filesize", "1000000", "--header", "Accept: application/vnd.github+json", "--user-agent",
            "Super-MD-updater", LATEST_API,
        ]
        .map(std::ffi::OsStr::new);
        let (button, status) = (button.clone(), status.clone());
        let finish = move |message: String| {
            button.set_sensitive(true);
            button.set_label(tr("Check for updates"));
            status.set_label(&message);
        };
        let process = match launcher.spawn(&argv) {
            Ok(process) => process,
            Err(_) => {
                finish(tr("Could not check: curl is not available. Open the release page instead.").to_owned());
                return;
            }
        };
        process.communicate_utf8_async(None, gio::Cancellable::NONE, move |outcome| {
            let message = match outcome {
                Ok((Some(body), _)) if !body.is_empty() => {
                    match serde_json::from_str::<serde_json::Value>(body.as_str())
                        .map_err(|_| tr("The update service sent an unreadable reply.").to_owned())
                        .and_then(|release| newer(&release, env!("CARGO_PKG_VERSION")))
                    {
                        Ok(Some(latest)) => trf!(
                            "Super MD {latest} is available. Open the release page to download it.",
                            latest = latest
                        ),
                        Ok(None) => trf!("You have the latest version ({version}).", version = env!("CARGO_PKG_VERSION")),
                        Err(reason) => reason,
                    }
                }
                _ => tr("Could not reach the update service. Check your connection and try again.").to_owned(),
            };
            finish(message);
        });
    });
    section.upcast()
}

#[cfg(test)]
mod tests {
    use super::{format_bytes, measure, newer, version};

    #[test]
    fn compares_release_versions() {
        assert_eq!(version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(version("1.2"), None);
        let release = serde_json::json!({ "tag_name": "v0.6.40", "draft": false, "prerelease": false });
        assert_eq!(newer(&release, "0.6.34"), Ok(Some("0.6.40".to_owned())));
        assert_eq!(newer(&release, "0.6.40"), Ok(None));
        let draft = serde_json::json!({ "tag_name": "v9.0.0", "draft": true });
        assert_eq!(newer(&draft, "0.6.34"), Ok(None));
    }

    #[test]
    fn measures_without_following_links() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a"), b"12345").unwrap();
        std::fs::create_dir(folder.path().join("sub")).unwrap();
        std::fs::write(folder.path().join("sub/b"), b"123").unwrap();
        std::os::unix::fs::symlink("/usr", folder.path().join("link")).unwrap();
        let mut budget = 100;
        assert_eq!(measure(&[folder.path().to_path_buf()], &mut budget), (8, 2, true));
        assert_eq!(format_bytes(8), "8 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
    }
}
