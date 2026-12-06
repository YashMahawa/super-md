use anyhow::{bail, Context, Result};
use smd_portable::{Note, PortableDocument, MAX_FILE};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub struct OpenNote {
    pub path: PathBuf,
    note: Note,
    loaded: Vec<u8>,
}

impl OpenNote {
    pub fn open(path: &Path) -> Result<Self> {
        let path = fs::canonicalize(path)?;
        let loaded = read_bounded(&path)?;
        let note = Note::decode(loaded.clone(), extension(&path))?;
        let opened = Self { path, note, loaded };
        if opened.markdown().contains('\0') {
            bail!("The note contains a NUL character.");
        }
        Ok(opened)
    }

    pub fn markdown(&self) -> &str {
        match &self.note {
            Note::Markdown { text, .. } => text,
            Note::Portable { document, .. } => &document.markdown,
        }
    }

    pub fn save(&mut self, markdown: String) -> Result<()> {
        if read_bounded(&self.path)? != self.loaded {
            bail!("The note changed on disk. Use Save As to save a separate copy.");
        }
        let note = match &self.note {
            Note::Markdown { text, utf8_bom } => Note::Markdown {
                text: if text.contains("\r\n") && !text.replace("\r\n", "").contains('\n') {
                    markdown.replace('\n', "\r\n")
                } else {
                    markdown
                },
                utf8_bom: *utf8_bom,
            },
            Note::Portable {
                document,
                compressed,
            } => Note::Portable {
                document: PortableDocument {
                    markdown,
                    ..clone_portable(document)
                },
                compressed: *compressed,
            },
        };
        let bytes = encode(&note)?;
        let permissions = fs::metadata(&self.path)?.permissions();
        write_atomic(&self.path, &bytes, Some(permissions), true)?;
        self.loaded = bytes;
        self.note = note;
        Ok(())
    }
}

pub fn create(path: &Path, markdown: String, original: Option<&OpenNote>) -> Result<OpenNote> {
    let path = path
        .parent()
        .context("Missing parent folder")?
        .canonicalize()?
        .join(path.file_name().context("Missing note name")?);
    let note = if matches!(
        extension(&path).to_ascii_lowercase().as_str(),
        "smd" | "fmd"
    ) {
        let assets = match original.map(|original| &original.note) {
            Some(Note::Portable { document, .. }) => document.assets.clone(),
            _ => Default::default(),
        };
        let document = PortableDocument::new(markdown, assets);
        Note::Portable {
            document,
            compressed: extension(&path).eq_ignore_ascii_case("smd"),
        }
    } else {
        if matches!(original.map(|original| &original.note), Some(Note::Portable { document, .. }) if !document.assets.is_empty())
        {
            bail!("Choose .smd or .fmd to keep the embedded assets.");
        }
        Note::Markdown {
            text: markdown,
            utf8_bom: false,
        }
    };
    let loaded = encode(&note)?;
    write_atomic(&path, &loaded, None, false)?;
    Ok(OpenNote { path, note, loaded })
}

fn clone_portable(document: &PortableDocument) -> PortableDocument {
    PortableDocument {
        format: document.format.clone(),
        version: document.version,
        markdown: String::new(),
        assets: document.assets.clone(),
    }
}

fn extension(path: &Path) -> &str {
    path.extension()
        .and_then(|suffix| suffix.to_str())
        .unwrap_or("")
}

fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take((MAX_FILE + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE {
        bail!("Note exceeds 120 MB.");
    }
    Ok(bytes)
}

fn encode(note: &Note) -> Result<Vec<u8>> {
    match note {
        Note::Markdown { text, utf8_bom } => {
            let mut bytes = Vec::with_capacity(text.len() + 3);
            if *utf8_bom {
                bytes.extend([0xef, 0xbb, 0xbf]);
            }
            bytes.extend(text.bytes());
            if bytes.len() > MAX_FILE {
                bail!("Note exceeds 120 MB.");
            }
            Ok(bytes)
        }
        Note::Portable {
            document,
            compressed: false,
        } => Ok(document.encode()?.into_bytes()),
        Note::Portable {
            document,
            compressed: true,
        } => document.encode_compressed(),
    }
}

pub fn write_atomic(
    path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
    replace: bool,
) -> Result<()> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing parent folder")?)?;
    temp.write_all(bytes)?;
    if let Some(permissions) = permissions {
        temp.as_file().set_permissions(permissions)?;
    }
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_markdown_keeps_bom_and_crlf_and_detects_external_edits() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("note.md");
        fs::write(&path, b"\xef\xbb\xbf# Old\r\n").unwrap();
        let mut note = OpenNote::open(&path).unwrap();
        note.save("# New\n".into()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"\xef\xbb\xbf# New\r\n");
        fs::write(&path, "Outside").unwrap();
        assert!(note.save("Local".into()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "Outside");
    }

    #[test]
    fn portable_edits_keep_embedded_assets_and_save_as_cannot_clobber() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("note.smd");
        let assets = [(
            "assets/drawing.svg".into(),
            smd_portable::asset_data(
                "assets/drawing.svg",
                b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            )
            .unwrap(),
        )]
        .into();
        let portable = PortableDocument::new("# Sample".into(), assets);
        fs::write(&path, portable.encode_compressed().unwrap()).unwrap();
        let mut note = OpenNote::open(&path).unwrap();
        note.save("Edited".into()).unwrap();
        assert!(fs::read(&path).unwrap().starts_with(&[0x1f, 0x8b]));
        let Note::Portable { document, .. } = OpenNote::open(&path).unwrap().note else {
            panic!("Expected a portable note");
        };
        assert_eq!(document.markdown, "Edited");
        assert_eq!(document.assets, portable.assets);
        assert!(create(&path, "Overwrite".into(), None).is_err());
    }
}
