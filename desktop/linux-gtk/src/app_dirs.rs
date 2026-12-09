//! Where Reze keeps its settings, data and cache: `~/.config/reze`,
//! `~/.local/share/reze` and `~/.cache/reze` (or their XDG equivalents).
//!
//! Super MD (Reze's former name) used `…/super-md`. On the first start each
//! old folder is renamed to `…/reze` and replaced by a link to it, so older
//! tools that still use the old path (the agent CLI and MCP server of an
//! earlier install, scripts, a copy still running) read and write the same
//! files. When both folders already exist, whatever the new one lacks is moved
//! over and the rest is kept in `reze/super-md-leftovers-…`: nothing is lost.
//! The launcher script and install.sh do the same in shell.

use gtk::glib;
use std::path::{Path, PathBuf};

const NAME: &str = "reze";
const OLD_NAME: &str = "super-md";

/// The installed app's folder: where `VERSION`, `install-kind`, the engine
/// and the `reze` launcher script live. The binary itself is `bin/reze`
/// in packages (so system monitors show "reze"), else beside them (a
/// development build or preview).
pub(crate) fn install_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    match dir.parent() {
        Some(parent) if dir.file_name().is_some_and(|name| name == "bin") && parent.join("VERSION").is_file() => Some(parent.to_path_buf()),
        _ => Some(dir.to_path_buf()),
    }
}

/// `name` in the installed app's folder (`install_dir`).
pub(crate) fn installed(name: &str) -> Option<PathBuf> {
    install_dir().map(|dir| dir.join(name))
}

pub(crate) fn config() -> PathBuf {
    glib::user_config_dir().join(NAME)
}

pub(crate) fn data() -> PathBuf {
    glib::user_data_dir().join(NAME)
}

pub(crate) fn cache() -> PathBuf {
    glib::user_cache_dir().join(NAME)
}

/// Move Super MD's folders to Reze's (once) and leave links behind.
pub(crate) fn migrate() {
    for base in [glib::user_config_dir(), glib::user_data_dir(), glib::user_cache_dir()] {
        if base.is_dir() {
            if let Err(error) = migrate_in(&base) {
                eprintln!("reze: could not move {} to {}: {error}", base.join(OLD_NAME).display(), base.join(NAME).display());
            }
        }
    }
}

fn migrate_in(base: &Path) -> std::io::Result<()> {
    let (old, new) = (base.join(OLD_NAME), base.join(NAME));
    let Ok(meta) = std::fs::symlink_metadata(&old) else {
        // A fresh start: create the folder and the old name as a link to it.
        std::fs::create_dir_all(&new)?;
        return link(&old);
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(()); // already migrated, or not ours to touch
    }
    if std::fs::symlink_metadata(&new).is_err() {
        std::fs::rename(&old, &new)?;
    } else {
        for entry in std::fs::read_dir(&old)? {
            let entry = entry?;
            let target = new.join(entry.file_name());
            if std::fs::symlink_metadata(&target).is_err() {
                std::fs::rename(entry.path(), target)?;
            }
        }
        if std::fs::remove_dir(&old).is_err() {
            let stamp = glib::DateTime::now_local()
                .and_then(|now| now.format("%Y%m%d-%H%M%S"))
                .map(|text| text.to_string())
                .unwrap_or_else(|_| std::process::id().to_string());
            std::fs::rename(&old, new.join(format!("super-md-leftovers-{stamp}")))?;
        }
    }
    link(&old)
}

fn link(old: &Path) -> std::io::Result<()> {
    match std::os::unix::fs::symlink(NAME, old) {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_folders_move_and_stay_reachable() {
        let base = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(base.path().join("super-md/sub")).unwrap();
        std::fs::write(base.path().join("super-md/sub/native-gtk.ini"), "settings").unwrap();
        migrate_in(base.path()).unwrap();
        assert_eq!(std::fs::read_to_string(base.path().join("reze/sub/native-gtk.ini")).unwrap(), "settings");
        assert_eq!(std::fs::read_link(base.path().join("super-md")).unwrap(), Path::new("reze"));
        assert_eq!(std::fs::read_to_string(base.path().join("super-md/sub/native-gtk.ini")).unwrap(), "settings");
        migrate_in(base.path()).unwrap(); // idempotent
        assert_eq!(std::fs::read_link(base.path().join("super-md")).unwrap(), Path::new("reze"));
    }

    #[test]
    fn both_folders_merge_without_losing_anything() {
        let base = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(base.path().join("super-md")).unwrap();
        std::fs::create_dir_all(base.path().join("reze")).unwrap();
        std::fs::write(base.path().join("super-md/native-gtk.ini"), "old settings").unwrap();
        std::fs::write(base.path().join("super-md/recent.json"), "old").unwrap();
        std::fs::write(base.path().join("reze/recent.json"), "new").unwrap();
        migrate_in(base.path()).unwrap();
        assert_eq!(std::fs::read_to_string(base.path().join("reze/native-gtk.ini")).unwrap(), "old settings");
        assert_eq!(std::fs::read_to_string(base.path().join("reze/recent.json")).unwrap(), "new");
        let leftovers: Vec<_> = std::fs::read_dir(base.path().join("reze"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("super-md-leftovers-"))
            .collect();
        assert_eq!(leftovers.len(), 1);
        assert_eq!(std::fs::read_to_string(leftovers[0].path().join("recent.json")).unwrap(), "old");
        assert_eq!(std::fs::read_link(base.path().join("super-md")).unwrap(), Path::new("reze"));
    }

    #[test]
    fn a_fresh_start_links_the_old_name() {
        let base = tempfile::tempdir().unwrap();
        migrate_in(base.path()).unwrap();
        assert!(base.path().join("reze").is_dir());
        assert_eq!(std::fs::read_link(base.path().join("super-md")).unwrap(), Path::new("reze"));
    }

    #[test]
    fn a_plain_file_under_the_old_name_is_left_alone() {
        let base = tempfile::tempdir().unwrap();
        std::fs::write(base.path().join("super-md"), "not ours").unwrap();
        migrate_in(base.path()).unwrap();
        assert_eq!(std::fs::read_to_string(base.path().join("super-md")).unwrap(), "not ours");
    }
}
