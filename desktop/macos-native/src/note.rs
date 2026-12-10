//! Opening and saving notes: Markdown, and Reze's portable `.smd`/`.fmd`
//! (plain or gzip JSON with embedded assets), through the shared crate.

use std::path::Path;

use smd_portable::Note;

/// What a note was stored as, so saving keeps its format.
pub enum Container {
    Markdown { bom: bool },
    Portable { note: Note },
}

impl Container {
    /// A new portable note (gzip JSON, as Reze saves `.smd`), no pictures yet.
    pub fn portable() -> Self {
        let document = smd_portable::PortableDocument::new(String::new(), Default::default());
        Self::Portable { note: Note::Portable { document, compressed: true } }
    }
}

pub fn open(path: &Path) -> anyhow::Result<(String, Container)> {
    let raw = std::fs::read(path)?;
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("md").to_ascii_lowercase();
    Ok(match Note::decode(raw, &extension)? {
        Note::Markdown { text, utf8_bom } => (text, Container::Markdown { bom: utf8_bom }),
        note @ Note::Portable { .. } => {
            let Note::Portable { document, .. } = &note else { unreachable!() };
            (document.markdown.clone(), Container::Portable { note })
        }
    })
}

/// What a note's file held when Reze last read or wrote it, to notice
/// another app changing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disk {
    len: u64,
    modified: Option<std::time::SystemTime>,
    hash: u64,
}

impl Disk {
    pub fn read(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let meta = std::fs::metadata(path).ok()?;
        Some(Self { len: meta.len(), modified: meta.modified().ok(), hash: hash(&bytes) })
    }

    /// The file's new state when its content differs from what Reze knows
    /// (a touch that keeps the bytes is not a change); `None` when the same
    /// or gone.
    pub fn changed(&self, path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if meta.len() == self.len && meta.modified().ok() == self.modified {
            return None;
        }
        let now = Self::read(path)?;
        (now.hash != self.hash).then_some(now)
    }
}

fn hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Write the note atomically (a sibling temp file renamed over it).
pub fn save(path: &Path, container: &mut Container, text: &str) -> anyhow::Result<()> {
    let bytes = match container {
        Container::Markdown { bom } => {
            let mut bytes = Vec::with_capacity(text.len() + 3);
            if *bom {
                bytes.extend_from_slice("\u{feff}".as_bytes());
            }
            bytes.extend_from_slice(text.as_bytes());
            bytes
        }
        Container::Portable { note } => {
            let Note::Portable { document, compressed } = note else { unreachable!() };
            document.markdown = text.to_owned();
            if *compressed {
                document.encode_compressed()?
            } else {
                document.encode()?.into_bytes()
            }
        }
    };
    let folder = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temporary = folder.join(format!(".{name}.reze-save"));
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod disk_tests {
    use super::Disk;

    #[test]
    fn another_apps_edit_is_noticed_and_a_touch_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("a.md");
        std::fs::write(&note, "one").unwrap();
        let known = Disk::read(&note).unwrap();
        assert_eq!(known.changed(&note), None);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&note, "one").unwrap();
        assert_eq!(known.changed(&note), None, "same bytes rewritten");
        std::fs::write(&note, "two!").unwrap();
        let now = known.changed(&note).expect("new bytes");
        assert_eq!(now.changed(&note), None);
    }
}
