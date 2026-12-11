//! The open windows and their tabs, kept beside the settings so the next
//! launch brings them back, as GTK's `native-gtk-session.json`: each
//! window's notes (by path; Untitled ones only with their words), the tab
//! that was showing, and any unsaved text. Written a moment after a change
//! and on quitting; a crash loses at most that moment.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

const FILE: &str = "session.json";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    /// `None` for an Untitled note.
    pub path: Option<PathBuf>,
    /// Unsaved words, when there are any.
    pub draft: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

fn file() -> Option<PathBuf> {
    crate::theme::config_dir().map(|dir| dir.join(FILE))
}

pub fn write(windows: &[Window]) {
    if let Some(path) = file() {
        if let Err(error) = write_to(&path, windows) {
            eprintln!("Could not keep the open tabs: {error}");
        }
    }
}

pub fn read() -> Vec<Window> {
    file().map(|path| read_from(&path)).unwrap_or_default()
}

fn write_to(path: &Path, windows: &[Window]) -> std::io::Result<()> {
    let windows: Vec<Value> = windows
        .iter()
        .map(kept)
        .filter(|window| !window.tabs.is_empty())
        .map(|window| {
            let tabs: Vec<Value> = window
                .tabs
                .iter()
                .map(|tab| json!({ "path": tab.path.as_ref().map(|path| path.to_string_lossy()), "draft": tab.draft }))
                .collect();
            json!({ "active": window.active, "tabs": tabs })
        })
        .collect();
    if windows.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, json!({ "version": 1, "windows": windows }).to_string())?;
    std::fs::rename(&partial, path)
}

/// A window as it is worth keeping: an Untitled note only with words in
/// it; the showing tab counted among those kept.
fn kept(window: &Window) -> Window {
    let mut active = 0;
    let tabs = window
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, tab)| tab.path.is_some() || tab.draft.as_deref().is_some_and(|draft| !draft.trim().is_empty()))
        .inspect(|(index, _)| active += usize::from(*index < window.active))
        .map(|(_, tab)| tab.clone())
        .collect::<Vec<_>>();
    let active = if window.tabs.get(window.active).is_some_and(|tab| tabs.contains(tab)) { active } else { active.saturating_sub(1) };
    Window { active: active.min(tabs.len().saturating_sub(1)), tabs }
}

fn read_from(path: &Path) -> Vec<Window> {
    let Some(value) = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()) else {
        return Vec::new();
    };
    value["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|window| Window {
            active: window["active"].as_u64().unwrap_or(0) as usize,
            tabs: window["tabs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|tab| Tab { path: tab["path"].as_str().map(PathBuf::from), draft: tab["draft"].as_str().map(str::to_owned) })
                .collect(),
        })
        .map(|window| kept(&window))
        .filter(|window| !window.tabs.is_empty())
        .collect()
}

/// The last session's drafts from before windows were kept
/// (`crate::drafts`), as one window of them.
pub fn from_drafts(drafts: Vec<(String, String)>) -> Vec<Window> {
    let tabs: Vec<Tab> = drafts
        .into_iter()
        .map(|(key, text)| Tab { path: (!key.starts_with("untitled:")).then(|| PathBuf::from(key)), draft: Some(text) })
        .collect();
    if tabs.is_empty() { Vec::new() } else { vec![Window { tabs, active: 0 }] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_round_trip_without_empty_untitled_notes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let first = Window {
            tabs: vec![
                Tab { path: Some("/n/a.md".into()), draft: None },
                Tab { path: None, draft: Some(String::new()) },
                Tab { path: None, draft: Some("words".into()) },
            ],
            active: 2,
        };
        let second = Window { tabs: vec![Tab { path: Some("/n/b.md".into()), draft: Some("# B*".into()) }], active: 0 };
        let blank = Window { tabs: vec![Tab::default()], active: 0 };
        write_to(&path, &[first, second.clone(), blank]).unwrap();
        let back = read_from(&path);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].tabs.len(), 2);
        assert_eq!(back[0].active, 1, "the showing tab stays the showing one");
        assert_eq!(back[0].tabs[1].draft.as_deref(), Some("words"));
        assert_eq!(back[1], second);
        // Nothing worth keeping removes the file.
        write_to(&path, &[Window { tabs: vec![Tab::default()], active: 0 }]).unwrap();
        assert!(!path.exists());
        assert!(read_from(&path).is_empty());
    }

    #[test]
    fn a_dropped_showing_tab_falls_back_to_its_neighbour() {
        let window = Window { tabs: vec![Tab { path: Some("/a".into()), draft: None }, Tab::default()], active: 1 };
        assert_eq!(kept(&window).active, 0);
    }

    #[test]
    fn old_drafts_become_one_window() {
        let windows = from_drafts(vec![("/n/a.md".into(), "A".into()), ("untitled:1".into(), "new".into())]);
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].tabs[0].path.as_deref(), Some(Path::new("/n/a.md")));
        assert_eq!(windows[0].tabs[1].path, None);
        assert!(from_drafts(Vec::new()).is_empty());
    }
}
