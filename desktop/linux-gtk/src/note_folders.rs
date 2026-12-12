//! Which folders of a workspace hold notes, and which folders are expanded
//! in the folder list.
//!
//! Keep empty folders ready for the first note. Asset and code trees are
//! hidden from the folder list. One background walk per workspace folder
//! finds them; the result is shared by every window's list. It is redone
//! (debounced, off the main thread) when a listed folder changes or a file
//! appears in one of the hidden folders, which are watched, so a folder
//! shows again as soon as a note lands in it.
use gtk::{gio, glib, prelude::*};
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Entries read at most per walk; folders beyond stay visible.
const MAX_WALK: usize = 40_000;
/// Hidden folders watched for a note appearing, at most.
const MAX_WATCHED: usize = 256;
/// Quiet time before a rescan after a change.
const SETTLE: Duration = Duration::from_millis(700);
/// Expanded folders remembered, at most.
const MAX_EXPANDED: usize = 2000;

/// Folders never walked (and so hidden): dot folders and build output.
fn skipped(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "node_modules" | "target" | "__pycache__")
}

/// Hide folders without notes or empty descendants, plus skipped trees.
/// Folders the walk could not finish (past `limit` entries, unreadable)
/// count as holding notes, so nothing that might matter is hidden.
pub(super) fn hidden_folders(root: &Path, limit: usize) -> HashSet<PathBuf> {
    let mut order: Vec<PathBuf> = Vec::new();
    let mut parent_of: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut has: HashSet<PathBuf> = HashSet::new();
    let mut empty_skipped: Vec<PathBuf> = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    let mut seen = 0;
    let mut truncated = false;
    while let Some(folder) = pending.pop() {
        if truncated {
            has.insert(folder.clone());
            order.push(folder);
            continue;
        }
        order.push(folder.clone());
        let Ok(entries) = std::fs::read_dir(&folder) else {
            has.insert(folder);
            continue;
        };
        // An empty directory is a destination for a new note. Propagate it
        // to its ancestors just like a note, including after a restart.
        let mut entries = entries.peekable();
        if entries.peek().is_none() {
            has.insert(folder.clone());
        }
        for entry in entries.flatten() {
            seen += 1;
            if seen > limit {
                truncated = true;
                has.insert(folder.clone());
                break;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                if skipped(&name) {
                    empty_skipped.push(path);
                } else {
                    parent_of.insert(path.clone(), folder.clone());
                    pending.push(path);
                }
            } else if !has.contains(&folder) && crate::workspace::is_note_path(&path) {
                has.insert(folder.clone());
            }
        }
    }
    // Children come after their parents in `order`: walk back up.
    for folder in order.iter().rev() {
        if has.contains(folder) {
            if let Some(parent) = parent_of.get(folder) {
                has.insert(parent.clone());
            }
        }
    }
    order
        .into_iter()
        .filter(|folder| folder != root && !has.contains(folder))
        .chain(empty_skipped)
        .collect()
}

/// The shared scan of one workspace folder.
pub(super) struct NoteFolders {
    root: PathBuf,
    /// `None` until the first walk finishes: show every folder meanwhile.
    empty: RefCell<Option<Rc<HashSet<PathBuf>>>>,
    /// Filters to re-run when the result changes.
    filters: RefCell<Vec<glib::WeakRef<gtk::CustomFilter>>>,
    pending: RefCell<Option<glib::SourceId>>,
    scanning: std::cell::Cell<bool>,
    again: std::cell::Cell<bool>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
}

thread_local! {
    static SCANS: RefCell<HashMap<PathBuf, Weak<NoteFolders>>> = RefCell::new(HashMap::new());
}

impl NoteFolders {
    /// The scan for `root`, shared while any folder list shows it.
    pub(super) fn for_root(root: &Path) -> Rc<Self> {
        SCANS.with(|scans| {
            let mut scans = scans.borrow_mut();
            scans.retain(|_, scan| scan.strong_count() > 0);
            if let Some(scan) = scans.get(root).and_then(Weak::upgrade) {
                return scan;
            }
            let scan = Rc::new(Self {
                root: root.to_path_buf(),
                empty: RefCell::new(None),
                filters: RefCell::new(Vec::new()),
                pending: RefCell::new(None),
                scanning: std::cell::Cell::new(false),
                again: std::cell::Cell::new(false),
                monitors: RefCell::new(Vec::new()),
            });
            scans.insert(root.to_path_buf(), Rc::downgrade(&scan));
            scan.rescan();
            scan
        })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// Re-run `filter` whenever the hidden set changes.
    pub(super) fn follow(&self, filter: &gtk::CustomFilter) {
        let mut filters = self.filters.borrow_mut();
        filters.retain(|known| known.upgrade().is_some());
        filters.push(filter.downgrade());
    }

    /// Whether this folder should be filtered out of the tree.
    pub(super) fn is_hidden(&self, folder: &Path) -> bool {
        self.empty.borrow().as_ref().is_some_and(|empty| empty.contains(folder))
    }

    /// Rescan once things have been quiet for a moment.
    pub(super) fn changed(self: &Rc<Self>) {
        if let Some(old) = self.pending.borrow_mut().take() {
            old.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(SETTLE, move || {
            if let Some(scan) = weak.upgrade() {
                scan.pending.take();
                scan.rescan();
            }
        });
        self.pending.replace(Some(id));
    }

    fn rescan(self: &Rc<Self>) {
        if self.scanning.replace(true) {
            self.again.set(true);
            return;
        }
        let root = self.root.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || hidden_folders(&root, MAX_WALK)).await.unwrap_or_default();
            let Some(scan) = weak.upgrade() else { return };
            scan.scanning.set(false);
            let unchanged = scan.empty.borrow().as_ref().is_some_and(|old| **old == found);
            if !unchanged {
                scan.watch(&found);
                scan.empty.replace(Some(Rc::new(found)));
                for filter in scan.filters.borrow().iter().filter_map(|filter| filter.upgrade()) {
                    filter.changed(gtk::FilterChange::Different);
                }
            }
            if scan.again.replace(false) {
                scan.changed();
            }
        });
    }

    /// Watch the hidden folders nearest the root: a note created in one
    /// (or below, once its new folder is seen) brings it back.
    fn watch(self: &Rc<Self>, empty: &HashSet<PathBuf>) {
        let mut folders: Vec<_> = empty.iter().filter(|path| !path.file_name().is_some_and(|name| skipped(&name.to_string_lossy()))).collect();
        folders.sort_by_key(|path| path.components().count());
        let monitors = folders
            .into_iter()
            .take(MAX_WATCHED)
            .filter_map(|folder| {
                let monitor = gio::File::for_path(folder)
                    .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
                    .ok()?;
                let weak = Rc::downgrade(self);
                monitor.connect_changed(move |_, _, _, event| {
                    // Removing the last non-note makes the directory visible,
                    // too. Leave all filesystem checks to the debounced worker.
                    if matches!(event,
                        gio::FileMonitorEvent::Created | gio::FileMonitorEvent::MovedIn
                        | gio::FileMonitorEvent::Renamed | gio::FileMonitorEvent::Deleted
                        | gio::FileMonitorEvent::MovedOut
                    ) {
                        if let Some(scan) = weak.upgrade() {
                            scan.changed();
                        }
                    }
                });
                Some(monitor)
            })
            .collect();
        for old in self.monitors.replace(monitors) {
            old.cancel();
        }
    }
}

impl Drop for NoteFolders {
    fn drop(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.remove();
        }
        for monitor in self.monitors.take() {
            monitor.cancel();
        }
    }
}

thread_local! {
    static EXPANDED: OnceCell<RefCell<Vec<String>>> = const { OnceCell::new() };
    static SAVE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

fn expanded_path() -> PathBuf {
    crate::app_dirs::config().join("native-gtk-folders.json")
}

fn with_expanded<T>(run: impl FnOnce(&mut Vec<String>) -> T) -> T {
    EXPANDED.with(|cell| {
        let list = cell.get_or_init(|| {
            use std::io::Read;
            let saved = std::fs::File::open(expanded_path())
                .ok()
                .and_then(|file| serde_json::from_reader::<_, Vec<String>>(file.take(1 << 20)).ok())
                .unwrap_or_default();
            RefCell::new(saved)
        });
        run(&mut list.borrow_mut())
    })
}

/// Whether the folder list showed `folder` expanded last time.
pub(super) fn is_expanded(folder: &Path) -> bool {
    let key = folder.to_string_lossy();
    with_expanded(|list| list.iter().any(|known| *known == key))
}

/// Remember `folder` as expanded or collapsed.
pub(super) fn set_expanded(folder: &Path, expanded: bool) {
    let key = folder.to_string_lossy().into_owned();
    let changed = with_expanded(|list| remember(list, key, expanded));
    if changed {
        save_soon();
    }
}

/// Forget every expanded folder under `root` (Collapse all).
pub(super) fn collapse_under(root: &Path) {
    let changed = with_expanded(|list| {
        let before = list.len();
        list.retain(|known| !Path::new(known).starts_with(root));
        list.len() != before
    });
    if changed {
        save_soon();
    }
}

fn remember(list: &mut Vec<String>, key: String, expanded: bool) -> bool {
    let position = list.iter().position(|known| *known == key);
    match (position, expanded) {
        (Some(_), true) | (None, false) => false,
        (Some(index), false) => {
            list.remove(index);
            true
        }
        (None, true) => {
            list.push(key);
            let excess = list.len().saturating_sub(MAX_EXPANDED);
            list.drain(..excess);
            true
        }
    }
}

fn save_soon() {
    SAVE.with(|pending| {
        if let Some(old) = pending.borrow_mut().take() {
            old.remove();
        }
        let id = glib::timeout_add_local_once(Duration::from_millis(400), || {
            SAVE.with(|pending| pending.borrow_mut().take());
            let list = with_expanded(|list| list.clone());
            let path = expanded_path();
            let saved = std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).and_then(|_| {
                let bytes = serde_json::to_vec(&list)?;
                gio::File::for_path(&path)
                    .replace_contents(&bytes, None, false, gio::FileCreateFlags::PRIVATE, gio::Cancellable::NONE)
                    .map(|_| ())
                    .map_err(std::io::Error::other)
            });
            if let Err(error) = saved {
                eprintln!("Could not save the folder list state: {error}");
            }
        });
        pending.borrow_mut().replace(id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tree(paths: &[&str]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for path in paths {
            let path = root.path().join(path);
            if path.to_string_lossy().ends_with('/') {
                fs::create_dir_all(&path).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, "x").unwrap();
            }
        }
        root
    }

    fn names(root: &Path, set: &HashSet<PathBuf>) -> Vec<String> {
        let mut names: Vec<_> = set.iter().map(|path| path.strip_prefix(root).unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn hide_asset_and_code_trees_but_keep_empty_and_text_folders() {
        let root = tree(&[
            "top.md",
            "course/week1/notes.smd",
            "course/images/plot.png",
            "course/images/raw/",
            "deep/a/b/c/idea.fmd",
            "code/src/main.rs",
            "assets/picture.png",
            "empty/",
            "upper/README.MD",
            "text/only.TXT", "planned/week1/",
        ]);
        let empty = hidden_folders(root.path(), MAX_WALK);
        assert_eq!(
            names(root.path(), &empty),
            ["assets", "code", "code/src"]
        );
    }

    #[test]
    fn dot_and_build_folders_are_hidden_even_with_notes() {
        let root = tree(&[".obsidian/x.md", "node_modules/pkg/README.md", "keep/n.md"]);
        let empty = hidden_folders(root.path(), MAX_WALK);
        assert_eq!(names(root.path(), &empty), [".obsidian", "node_modules"]);
    }

    #[test]
    fn an_unfinished_walk_hides_nothing_it_did_not_finish() {
        let root = tree(&["a/1.png", "a/2.png", "b/3.png", "c/4.png"]);
        // Too small a budget to read everything.
        let empty = hidden_folders(root.path(), 3);
        for folder in &empty {
            // Whatever is reported empty was read to the end.
            let count = fs::read_dir(folder).unwrap().count();
            assert!(count <= 1, "{folder:?}");
        }
        assert!(empty.len() < 3);
    }

    #[test]
    fn expanded_folders_are_remembered_once() {
        let mut list = Vec::new();
        assert!(remember(&mut list, "/a".into(), true));
        assert!(!remember(&mut list, "/a".into(), true));
        assert!(remember(&mut list, "/b".into(), true));
        assert!(remember(&mut list, "/a".into(), false));
        assert!(!remember(&mut list, "/a".into(), false));
        assert_eq!(list, ["/b"]);
    }
}
