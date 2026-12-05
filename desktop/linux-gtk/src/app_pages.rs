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

/// A pre-release identifier ("beta", "1"); numbers sort before words (SemVer).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Pre {
    Number(u64),
    Word(String),
}

/// "v0.6.35", "0.6.35" or "0.7.0-beta.1", ordered by SemVer precedence:
/// 0.6.35 < 0.7.0-beta.1 < 0.7.0-beta.2 < 0.7.0-rc.1 < 0.7.0.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    numbers: (u32, u32, u32),
    /// True for a release: it sorts after every pre-release of the same numbers.
    release: bool,
    pre: Vec<Pre>,
}

fn version(text: &str) -> Option<Version> {
    let text = text.trim().trim_start_matches('v');
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let mut parts = core.split('.').map(|part| part.parse::<u32>().ok());
    let numbers = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => Vec::new(),
        Some(pre) => pre
            .split('.')
            .map(|part| {
                if part.is_empty() || !part.chars().all(|c| c.is_ascii_alphanumeric()) {
                    None
                } else if part.chars().all(|c| c.is_ascii_digit()) {
                    part.parse().ok().map(Pre::Number)
                } else {
                    Some(Pre::Word(part.to_owned()))
                }
            })
            .collect::<Option<Vec<_>>>()?,
    };
    Some(Version { numbers, release: pre.is_empty(), pre })
}

/// The newest release's version when it is newer than this build.
///
/// Only stable releases are offered: GitHub's "latest release" never names a
/// pre-release, and one marked `prerelease` is ignored here too, so stable
/// users never get a beta. A beta build is offered the stable release of the
/// same or a later version (0.7.0 replaces 0.7.0-beta.1); newer betas are
/// installed from the release page.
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
    let kind = crate::updater::kind();
    section.append(&crate::settings::note(match kind {
        crate::updater::Kind::AppImage => tr("This AppImage updates itself: Super MD downloads the new version, checks its signature and replaces this file."),
        crate::updater::Kind::Manual => tr("This copy is not managed by a package manager. Download new versions from the release page."),
        _ => tr("Your package manager installs Super MD updates together with your other software."),
    }));
    if let Some(command) = crate::updater::package_command(kind) {
        let note = crate::settings::note(&trf!("Update command: {command}", command = command));
        note.set_selectable(true);
        section.append(&note);
    }
    if let Some(script) = crate::updater::launcher_script().filter(|_| crate::updater::installed_twice()) {
        section.append(&twice_notice(script));
    }
    let status = crate::settings::note("");
    status.set_visible(false);
    let action = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    action.set_visible(false);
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
    section.append(&action);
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
        let (button, status, action) = (button.clone(), status.clone(), action.clone());
        let finish = move |message: String, latest: Option<String>| {
            button.set_sensitive(true);
            button.set_label(tr("Check for updates"));
            status.set_label(&message);
            if let Some(latest) = latest {
                offer_update(&action, &status, kind, &latest);
            }
        };
        let process = match launcher.spawn(&argv) {
            Ok(process) => process,
            Err(_) => {
                finish(tr("Could not check: curl is not available. Open the release page instead.").to_owned(), None);
                return;
            }
        };
        process.communicate_utf8_async(None, gio::Cancellable::NONE, move |outcome| {
            let (message, latest) = match outcome {
                Ok((Some(body), _)) if !body.is_empty() => {
                    match serde_json::from_str::<serde_json::Value>(body.as_str())
                        .map_err(|_| tr("The update service sent an unreadable reply.").to_owned())
                        .and_then(|release| newer(&release, env!("CARGO_PKG_VERSION")))
                    {
                        Ok(Some(latest)) => (trf!("Super MD {latest} is available.", latest = latest), Some(latest)),
                        Ok(None) => (trf!("You have the latest version ({version}).", version = env!("CARGO_PKG_VERSION")), None),
                        Err(reason) => (reason, None),
                    }
                }
                _ => (tr("Could not reach the update service. Check your connection and try again.").to_owned(), None),
            };
            finish(message, latest);
        });
    });
    section.upcast()
}

/// Two installs: offer to move the per-user one aside so the package runs.
fn twice_notice(script: PathBuf) -> gtk::Widget {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let note = crate::settings::note(tr("Super MD is installed twice: by your package manager and as an AppImage in your home folder. The copy in your home folder runs instead of the package."));
    let button = gtk::Button::with_label(tr("Use the package only"));
    button.add_css_class("pill");
    button.set_halign(gtk::Align::Start);
    column.append(&note);
    column.append(&button);
    button.connect_clicked(move |button| {
        button.set_sensitive(false);
        let argv = [script.as_os_str(), std::ffi::OsStr::new("remove-user-install")];
        let note = note.clone();
        let button = button.clone();
        match gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE) {
            Ok(process) => process.wait_check_async(gio::Cancellable::NONE, move |outcome| {
                if outcome.is_ok() {
                    note.set_label(tr("Moved the copy in your home folder aside. Start Super MD again from your app launcher."));
                    button.set_visible(false);
                } else {
                    note.set_label(tr("Could not move the copy in your home folder aside."));
                    button.set_sensitive(true);
                }
            }),
            Err(_) => {
                note.set_label(tr("Could not move the copy in your home folder aside."));
                button.set_sensitive(true);
            }
        }
    });
    column.upcast()
}

/// What to do about an available update, by install kind.
fn offer_update(action: &gtk::Box, status: &gtk::Label, kind: crate::updater::Kind, latest: &str) {
    use crate::updater::Kind;
    while let Some(child) = action.first_child() {
        action.remove(&child);
    }
    action.set_visible(true);
    if let Some(command) = crate::updater::package_command(kind) {
        status.set_label(&trf!(
            "Super MD {latest} is available. Update it with your package manager: {command}",
            latest = latest,
            command = command
        ));
        let copy = gtk::Button::with_label(tr("Copy command"));
        copy.add_css_class("pill");
        copy.connect_clicked(move |button| button.clipboard().set_text(command));
        action.append(&copy);
        return;
    }
    if kind != Kind::AppImage {
        status.set_label(&trf!("Super MD {latest} is available. Open the release page to download it.", latest = latest));
        action.set_visible(false);
        return;
    }
    let install = gtk::Button::with_label(tr("Download and install"));
    install.add_css_class("pill");
    let latest = latest.to_owned();
    let status = status.clone();
    let row = action.clone();
    install.connect_clicked(move |button| {
        button.set_sensitive(false);
        status.set_label(&trf!("Downloading Super MD {latest}…", latest = latest));
        download_appimage(latest.clone(), status.clone(), row.clone());
    });
    action.append(&install);
}

/// Download the AppImage and its signed checksums with curl, verify, swap.
fn download_appimage(latest: String, status: gtk::Label, action: gtk::Box) {
    use crate::updater::{appimage, appimage_asset, asset_url, install_appimage, SIGNATURE, SUMS};
    let Some(target) = appimage() else { return };
    let folder = target.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let name = appimage_asset(&latest);
    let staged = folder.join(format!(".{name}.download"));
    let sums = folder.join(format!(".{SUMS}.download"));
    let signature = folder.join(format!(".{SIGNATURE}.download"));
    let mut argv: Vec<String> = ["curl", "--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--max-time", "1800"]
        .map(String::from)
        .to_vec();
    for (file, asset) in [(&staged, name.as_str()), (&sums, SUMS), (&signature, SIGNATURE)] {
        argv.extend(["--output".to_owned(), file.display().to_string(), asset_url(&latest, asset)]);
    }
    let argv: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
    let cleanup = {
        let files = [staged.clone(), sums.clone(), signature.clone()];
        move || files.iter().for_each(|file| drop(std::fs::remove_file(file)))
    };
    let process = match gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDERR_SILENCE) {
        Ok(process) => process,
        Err(_) => {
            status.set_label(tr("Could not download: curl is not available."));
            return;
        }
    };
    process.wait_check_async(gio::Cancellable::NONE, move |result| {
        let outcome = result.map_err(|_| tr("The download failed. Check your connection and try again.").to_owned()).and_then(|_| {
            let sums = std::fs::read(&sums).map_err(|error| error.to_string())?;
            let signature = std::fs::read(&signature).map_err(|error| error.to_string())?;
            install_appimage(&staged, &target, &sums, &signature, &name)
        });
        cleanup();
        while let Some(child) = action.first_child() {
            action.remove(&child);
        }
        match outcome {
            Ok(()) => {
                crate::updater::refresh_desktop_entry(&target);
                status.set_label(&trf!("Super MD {latest} is installed. Restart to use it.", latest = latest));
                let restart = gtk::Button::with_label(tr("Restart now"));
                restart.add_css_class("pill");
                restart.connect_clicked(move |button| {
                    // Start the new copy once this one has quit, so it does
                    // not hand its window back to this process.
                    let relaunch = [
                        std::ffi::OsStr::new("sh"),
                        std::ffi::OsStr::new("-c"),
                        std::ffi::OsStr::new("sleep 1.5; exec \"$0\""),
                        target.as_os_str(),
                    ];
                    if gio::Subprocess::newv(&relaunch, gio::SubprocessFlags::NONE).is_ok() {
                        if let Some(app) = button.root().and_downcast::<gtk::Window>().and_then(|window| window.application()) {
                            app.quit();
                        }
                    }
                });
                action.append(&restart);
            }
            Err(error) => {
                status.set_label(&trf!("The update was not installed: {error}", error = error));
                action.set_visible(false);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{format_bytes, measure, newer, version};

    #[test]
    fn compares_release_versions() {
        assert_eq!(version("v1.2.3").map(|v| v.numbers), Some((1, 2, 3)));
        assert_eq!(version("1.2"), None);
        assert_eq!(version("1.2.3-"), None);
        assert_eq!(version("1.2.3-beta..1"), None);
        let order = ["0.6.34", "0.7.0-alpha", "0.7.0-beta.1", "0.7.0-beta.2", "0.7.0-beta.10", "0.7.0-rc.1", "0.7.0", "0.7.1-beta.1", "0.7.1"];
        for pair in order.windows(2) {
            assert!(version(pair[0]).unwrap() < version(pair[1]).unwrap(), "{} < {}", pair[0], pair[1]);
        }
        let stable = serde_json::json!({ "tag_name": "v0.7.0", "draft": false, "prerelease": false });
        assert_eq!(newer(&stable, "0.7.0-beta.1"), Ok(Some("0.7.0".to_owned())));
        let old_stable = serde_json::json!({ "tag_name": "v0.6.34", "draft": false, "prerelease": false });
        assert_eq!(newer(&old_stable, "0.7.0-beta.1"), Ok(None));
        let beta = serde_json::json!({ "tag_name": "v0.7.0-beta.2", "draft": false, "prerelease": true });
        assert_eq!(newer(&beta, "0.6.34"), Ok(None));
        assert_eq!(newer(&beta, "0.7.0-beta.1"), Ok(None));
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
