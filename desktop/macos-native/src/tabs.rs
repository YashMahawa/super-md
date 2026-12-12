//! Open notes beyond the one on screen. The window shows one note at a
//! time; switching tabs parks its state here and brings another back.

use std::path::PathBuf;

use crate::note::Container;

#[derive(Default)]
pub struct Parked {
    pub path: Option<PathBuf>,
    pub source: String,
    pub container: Option<Container>,
    pub dirty: bool,
    pub mode: u8,
    /// Scroll offset from the top, restored on return.
    pub scroll: f64,
    /// The step each of the note's decks shows, by deck (`stepnav::identity`).
    pub decks: std::collections::HashMap<u64, usize>,
    /// The file as Reze last read or wrote it.
    pub disk: Option<crate::note::Disk>,
    /// Another app changed the file while it had unsaved edits.
    pub conflict: bool,
    /// An Untitled note's pictures waiting in the new-note folder.
    pub untitled_assets: Vec<PathBuf>,
}

impl Parked {
    pub fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|path| path.file_stem())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned());
        if self.dirty { format!("{name} •") } else { name }
    }
}

/// All tabs: `slots[current]` is a placeholder for the note on screen.
#[derive(Default)]
pub struct Tabs {
    pub slots: Vec<Parked>,
    pub current: usize,
}

impl Tabs {
    /// The tab already showing `path`, if any.
    pub fn find(&self, path: &std::path::Path, on_screen: Option<&std::path::Path>) -> Option<usize> {
        let same = |other: &std::path::Path| {
            other == path || (other.canonicalize().ok().is_some() && other.canonicalize().ok() == path.canonicalize().ok())
        };
        if on_screen.is_some_and(same) {
            return Some(self.current);
        }
        self.slots.iter().enumerate().find(|(i, slot)| *i != self.current && slot.path.as_deref().is_some_and(same)).map(|(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_mark_unsaved_notes() {
        let mut tab = Parked { path: Some("/x/Physics notes.smd".into()), ..Default::default() };
        assert_eq!(tab.title(), "Physics notes");
        tab.dirty = true;
        assert_eq!(tab.title(), "Physics notes •");
        assert_eq!(Parked::default().title(), "Untitled");
    }

    #[test]
    fn finds_an_open_note() {
        let tabs = Tabs {
            slots: vec![Parked::default(), Parked { path: Some("/a/b.md".into()), ..Default::default() }],
            current: 0,
        };
        assert_eq!(tabs.find(std::path::Path::new("/a/b.md"), None), Some(1));
        assert_eq!(tabs.find(std::path::Path::new("/a/c.md"), Some(std::path::Path::new("/a/c.md"))), Some(0));
        assert_eq!(tabs.find(std::path::Path::new("/a/d.md"), None), None);
    }
}
