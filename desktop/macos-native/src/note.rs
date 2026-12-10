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
